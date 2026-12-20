import 'dart:async';
import 'dart:convert';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:web_socket_channel/io.dart';
import 'package:web_socket_channel/web_socket_channel.dart';
import '../protocol/auth.dart';
import '../protocol/codec.dart';
import '../protocol/frame.dart';
import '../protocol/secure.dart';
import 'backoff.dart';
import 'credentials.dart';
import 'network.dart';
import 'pairing.dart';

enum LinkState { connecting, online, offline, unpaired }

class RpcResult {
  final int status;
  final dynamic body;
  RpcResult(this.status, this.body);
  bool get ok => status >= 200 && status < 300;
}

class RemoteException implements Exception {
  final String message;
  RemoteException(this.message);
  @override
  String toString() => message;
}

/// One live, authenticated, end-to-end encrypted link to the paired desktop, kept up with
/// backoff. RPC goes through the desktop's allowlist; events stream back.
///
/// It also recovers by itself: it pings so a dead path is noticed, retries quickly after a drop, and
/// reconnects at once when the network changes or the app comes back to the front.
class RemoteConnection extends ChangeNotifier {
  final Credentials cred;
  final http.Client _http;
  final NetworkWatcher _net;
  final Backoff _backoff;
  final Duration netDebounce, pingEvery;

  RemoteConnection(
    this.cred, {
    http.Client? client,
    NetworkWatcher? network,
    Backoff? backoff,
    this.netDebounce = const Duration(milliseconds: 700),
    this.pingEvery = const Duration(seconds: 20),
  })  : _http = client ?? http.Client(),
        _net = network ?? ConnectivityPlusWatcher(),
        _backoff = backoff ?? Backoff();

  /// How many times a connection to the desktop was fully set up. For diagnostics and tests.
  int connectCount = 0;

  LinkState state = LinkState.connecting;
  String? lastError;
  final _events = StreamController<Map<String, dynamic>>.broadcast();
  Stream<Map<String, dynamic>> get events => _events.stream;

  WebSocketChannel? _ws;
  SecureChannel? _chan;
  final _pending = <int, Completer<RpcResult>>{};
  int _nextId = 0;
  bool _closed = false;
  Future<void> _inbox = Future.value(); // records must be opened in order

  // Waiting between attempts can be cut short: `_wake` ends the current wait, `_kick` remembers a request
  // that arrived while no wait was running (for example in the middle of connecting).
  Completer<void>? _wake;
  bool _kick = false;
  StreamSubscription<bool>? _netSub;
  Timer? _netTimer;

  void start() {
    _netSub = _net.changes.listen((online) {
      // Wi-Fi to mobile data fires several events in a row; act once, after things settle.
      _netTimer?.cancel();
      _netTimer = Timer(netDebounce, () {
        if (_closed) return;
        if (online) {
          reconnectNow();
        } else {
          lastError = 'No network connection.';
          notifyListeners();
        }
      });
    });
    _loop();
  }

  /// Drop the current connection (if any) and connect again right now, without waiting out a back-off.
  void reconnectNow() {
    if (_closed || state == LinkState.unpaired) return;
    _backoff.reset();
    _kick = true;
    final w = _wake;
    if (w != null && !w.isCompleted) w.complete();
    try {
      _ws?.sink.close(); // ends the read loop, which makes the main loop connect again
    } catch (_) {}
  }

  /// The app came back to the front. A connection can have died while the phone slept without anyone
  /// noticing, so check it with a tiny request; if it does not answer, replace it.
  Future<void> onResumed() async {
    if (_closed) return;
    if (state != LinkState.online) {
      reconnectNow();
      return;
    }
    try {
      final r = await rpc('GET', '/api/emergency', null, const Duration(seconds: 5));
      if (!r.ok) reconnectNow();
    } catch (_) {
      reconnectNow();
    }
  }

  Future<void> _sleep(Duration d) async {
    if (_kick) {
      _kick = false;
      return;
    }
    final c = _wake = Completer<void>();
    final t = Timer(d, () {
      if (!c.isCompleted) c.complete();
    });
    await c.future;
    t.cancel();
    _wake = null;
    _kick = false;
  }

  Future<void> _loop() async {
    while (!_closed) {
      if (!await _net.isOnline()) {
        // nothing to try until a network appears; the change listener wakes us
        lastError = 'No network connection.';
        _set(LinkState.offline);
        notifyListeners();
        await _sleep(const Duration(seconds: 30));
        continue;
      }
      final t0 = DateTime.now();
      try {
        _set(LinkState.connecting);
        await _connect();
        lastError ??= 'Connection lost. Reconnecting…';
      } catch (e) {
        lastError = e is RemoteException ? e.message : 'Cannot reach your desktop.';
      }
      _teardown();
      if (_closed || state == LinkState.unpaired) return;
      _set(LinkState.offline);
      if (DateTime.now().difference(t0).inSeconds > 60) _backoff.reset(); // it was healthy for a while
      await _sleep(_backoff.next());
    }
  }

  Future<void> _connect() async {
    try {
      requireSecureTransport(cred.accountUrl, cred.signalUrl); // also covers credentials saved before this rule
    } on PairingException catch (e) {
      throw RemoteException(e.message);
    }
    final tr = await _http.post(Uri.parse('${cred.accountUrl}/v1/ticket'),
        headers: {'content-type': 'application/json', 'authorization': 'Bearer ${cred.session}'}, body: jsonEncode({'host_id': cred.hostId}));
    if (tr.statusCode == 401) {
      _set(LinkState.unpaired); // revoked from the desktop, or the session expired
      throw RemoteException('This phone was removed from the desktop. Pair it again.');
    }
    if (tr.statusCode != 200) throw RemoteException('The account service refused (${tr.statusCode}).');
    final ticket = (jsonDecode(tr.body) as Map)['ticket'] as String;

    // The ping is what notices a dead path: if no answer comes, dart:io closes the socket.
    final ws = IOWebSocketChannel.connect(Uri.parse(cred.signalUrl), pingInterval: pingEvery);
    _ws = ws;
    await ws.ready.timeout(const Duration(seconds: 10), onTimeout: () => throw RemoteException('Could not reach the relay.'));
    final incoming = StreamIterator<dynamic>(ws.stream);
    Future<Map<String, dynamic>> next(String what) async {
      if (!await incoming.moveNext().timeout(const Duration(seconds: 15), onTimeout: () => throw RemoteException('Timed out waiting for $what.'))) {
        throw RemoteException('The connection closed while waiting for $what.');
      }
      return jsonDecode(incoming.current as String) as Map<String, dynamic>;
    }

    ws.sink.add(jsonEncode({'type': 'hello', 'ticket': ticket}));
    var m = await next('Signal');
    if (m['type'] == 'error') throw RemoteException(m['code'] == 'host_unavailable' ? 'Your desktop is offline.' : 'The server refused this phone.');

    // mutual authentication; the desktop's challenge arrives once it sees us join
    m = await next('the desktop');
    if (m['type'] != 'msg' || m['data']?['t'] != 'challenge') throw RemoteException('Unexpected reply from the desktop.');
    final ch = m['data']['c'] as Map<String, dynamic>;
    final eph = await Ephemeral.generate();
    final hostEph = unb64(ch['eph'] as String);
    final binding = Binding(eph.publicKey, hostEph);
    final id = await DeviceIdentity.fromSeed(unb64(cred.deviceSeed));
    ws.sink.add(jsonEncode({'type': 'msg', 'data': {'t': 'auth', 'a': await clientAuth(id, ticket, ch['nonce'] as String, binding)}}));
    m = await next('the desktop');
    if (m['data']?['t'] == 'refused') throw RemoteException('The desktop refused this phone.');
    if (m['data']?['t'] != 'host_auth') throw RemoteException('Unexpected reply from the desktop.');
    await clientFinish(unb64(cred.hostFp), ch['nonce'] as String, ticket, binding, m['data']['a'] as Map<String, dynamic>);
    _chan = await eph.establish(hostEph);
    lastError = null;
    connectCount++;
    _backoff.reset();
    _set(LinkState.online);

    final done = Completer<void>();
    while (await incoming.moveNext()) {
      final msg = jsonDecode(incoming.current as String) as Map<String, dynamic>;
      if (msg['type'] == 'error' || msg['type'] == 'closed') break;
      if (msg['type'] == 'msg' && msg['data']?['t'] == 'rec') {
        _inbox = _inbox.then((_) => _onRecord(msg['data']['d'] as String)).catchError((Object e) {
          if (!done.isCompleted) done.completeError(e);
        });
      }
      if (done.isCompleted) break;
    }
    if (done.isCompleted) await done.future;
  }

  Future<void> _onRecord(String d) async {
    final chan = _chan;
    if (chan == null) return;
    final f = Frame.decode(await chan.open(unb64(d)));
    final j = jsonDecode(utf8.decode(f.payload)) as Map<String, dynamic>;
    if (f.channel == Channel.rpc) {
      _pending.remove(j['id'])?.complete(RpcResult(j['status'] as int, j['body']));
    } else if (f.channel == Channel.events) {
      _events.add(Map<String, dynamic>.from(j['event'] as Map));
    }
  }

  Future<RpcResult> rpc(String method, String path, [Object? body, Duration timeout = const Duration(seconds: 30)]) async {
    final chan = _chan;
    final ws = _ws;
    if (state != LinkState.online || chan == null || ws == null) throw RemoteException('Not connected to your desktop.');
    final id = ++_nextId;
    final c = Completer<RpcResult>();
    _pending[id] = c;
    final payload = utf8.encode(jsonEncode({'id': id, 'method': method, 'path': path, 'body': ?body}));
    final rec = await chan.seal(Frame(Channel.rpc, Uint8List.fromList(payload)).encode());
    ws.sink.add(jsonEncode({'type': 'msg', 'data': {'t': 'rec', 'd': b64(rec)}}));
    return c.future.timeout(timeout, onTimeout: () {
      _pending.remove(id);
      throw RemoteException('The desktop did not answer.');
    });
  }

  void _teardown() {
    _chan = null;
    try {
      _ws?.sink.close();
    } catch (_) {}
    _ws = null;
    for (final p in _pending.values) {
      p.completeError(RemoteException('The connection dropped.'));
    }
    _pending.clear();
  }

  void _set(LinkState s) {
    if (state == s) return;
    state = s;
    notifyListeners();
  }

  Future<void> close() async {
    _closed = true;
    _netTimer?.cancel();
    await _netSub?.cancel();
    final w = _wake;
    if (w != null && !w.isCompleted) w.complete();
    _teardown();
    await _events.close();
  }
}
