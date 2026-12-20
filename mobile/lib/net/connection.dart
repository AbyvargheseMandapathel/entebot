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
import 'direct.dart';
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

/// The desktop is not connected to Signal. Another path would not help, so this does not count against the direct path.
class HostOffline extends RemoteException {
  HostOffline() : super('Your desktop is offline.');
}

/// `wss://host/signal` -> `wss://host/relay`
String relayUrlFor(String signalUrl) =>
    signalUrl.endsWith('/signal') ? '${signalUrl.substring(0, signalUrl.length - '/signal'.length)}/relay' : '${signalUrl.replaceAll(RegExp(r'/+$'), '')}/relay';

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

  /// Use the encrypted relay after this many failed attempts in a row over Signal's own path.
  final int relayAfter;

  /// Always use the relay (tests, or a user who knows their network blocks the other path).
  final bool forceRelay;

  /// Makes one direct (WebRTC) attempt. When null the direct path is not used.
  final DirectDialer Function()? directDialer;

  /// How long the direct path gets to open before the relay is used instead.
  final Duration directTimeout;

  RemoteConnection(
    this.cred, {
    http.Client? client,
    NetworkWatcher? network,
    Backoff? backoff,
    this.netDebounce = const Duration(milliseconds: 700),
    this.pingEvery = const Duration(seconds: 20),
    this.relayAfter = 2,
    this.forceRelay = false,
    this.directDialer,
    this.directTimeout = const Duration(seconds: 4),
  })  : _http = client ?? http.Client(),
        _net = network ?? ConnectivityPlusWatcher(),
        _backoff = backoff ?? Backoff();

  /// How many times a connection to the desktop was fully set up. For diagnostics and tests.
  int connectCount = 0;

  /// Whether the current (or last) connection runs over the relay. One path is picked before authenticating and
  /// kept for the whole session.
  bool viaRelay = false;

  /// Whether the current (or last) connection is a direct WebRTC channel.
  bool viaDirect = false;
  int _directFailures = 0;

  /// Which path carries the current connection, for display. Null unless online.
  String? get pathLabel => state != LinkState.online ? null : viaDirect ? 'Direct' : viaRelay ? 'Relay' : 'Server';
  DirectLink? _direct;
  int _pathFailures = 0;

  LinkState state = LinkState.connecting;
  String? lastError;
  final _events = StreamController<Map<String, dynamic>>.broadcast();
  Stream<Map<String, dynamic>> get events => _events.stream;

  WebSocketChannel? _ws; // carries the records
  WebSocketChannel? _sig; // Signal, kept open beside the relay so revocation reaches us
  void Function(Uint8List)? _sendRec;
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
    _directFailures = 0; // a new network may allow what the old one did not
    _kick = true;
    final w = _wake;
    if (w != null && !w.isCompleted) w.complete();
    _endSession(); // ends the read loop, which makes the main loop connect again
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
        if (e is! HostOffline && state != LinkState.unpaired) {
          // After a few failures on one path, try the other; a failed relay goes back to the first.
          _pathFailures = viaRelay ? 0 : _pathFailures + 1;
        }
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

    var relay = forceRelay || _pathFailures >= relayAfter;
    var direct = false;
    viaRelay = false;
    viaDirect = false;

    // The ping is what notices a dead path: if no answer comes, dart:io closes the socket.
    Future<WebSocketChannel> open(String url, String what) async {
      final w = IOWebSocketChannel.connect(Uri.parse(url), pingInterval: pingEvery);
      await w.ready.timeout(const Duration(seconds: 10), onTimeout: () => throw RemoteException('Could not reach $what.'));
      return w;
    }

    final sig = await open(cred.signalUrl, 'the relay');
    _sig = sig;
    final sigIn = StreamIterator<dynamic>(sig.stream);
    Future<Map<String, dynamic>> nextOn(StreamIterator<dynamic> it, String what) async {
      while (true) {
        if (!await it.moveNext().timeout(const Duration(seconds: 15), onTimeout: () => throw RemoteException('Timed out waiting for $what.'))) {
          throw RemoteException('The connection closed while waiting for $what.');
        }
        if (it.current is String) return jsonDecode(it.current as String) as Map<String, dynamic>;
      }
    }

    Never refused(Map<String, dynamic> m) =>
        throw m['code'] == 'host_unavailable' ? HostOffline() : RemoteException('The server refused this phone (${m['code']}).');

    sig.sink.add(jsonEncode({'type': 'hello', 'ticket': ticket}));
    var m = await nextOn(sigIn, 'Signal');
    if (m['type'] == 'error') refused(m);

    // Over Signal each message is wrapped as {type: msg, data}; over the relay it is sent as is.
    late StreamIterator<dynamic> incoming;
    late void Function(Map<String, dynamic>) sendData;
    Future<Map<String, dynamic>> read(String what) async {
      final j = await nextOn(incoming, what);
      if (j['type'] == 'error') refused(j);
      if (relay || direct) return j;
      if (j['type'] != 'msg') throw RemoteException('Unexpected reply from the desktop.');
      return Map<String, dynamic>.from(j['data'] as Map);
    }

    // TURN credentials for the direct path arrive with Signal's `ready`
    final turn = m['turn'];
    if (directDialer != null && !forceRelay && _directFailures < 2) {
      final dialer = directDialer!();
      try {
        final servers = <Map<String, dynamic>>[
          if (turn is Map && turn['urls'] is List && turn['username'] != null)
            {'urls': List<String>.from(turn['urls'] as List), 'username': turn['username'], 'credential': turn['credential']},
        ];
        final offer = await dialer.offer(servers, const Duration(seconds: 3));
        sig.sink.add(jsonEncode({'type': 'msg', 'data': {'t': 'rtc_offer', 'sdp': offer}}));
        Map<String, dynamic> a;
        while (true) {
          a = await nextOn(sigIn, 'the desktop');
          if (a['type'] == 'error') refused(a);
          if (a['type'] == 'msg' && a['data']?['t'] == 'rtc_answer') break; // the desktop's challenge over Signal is not for us
        }
        _direct = await dialer.accept(Map<String, dynamic>.from(a['data']['sdp'] as Map), directTimeout);
        direct = true;
      } on HostOffline {
        await dialer.close();
        rethrow;
      } catch (_) {
        await dialer.close(); // no direct path on this network; the relay is next, in this same attempt
        _directFailures++;
        relay = true;
      }
    }
    viaDirect = direct;
    viaRelay = relay && !direct;

    if (direct) {
      final link = _direct!;
      incoming = StreamIterator<dynamic>(link.messages);
      sendData = (d) => link.sendText(jsonEncode(d));
      _sendRec = (rec) => link.sendBinary(rec);
    } else if (!relay) {
      _ws = sig;
      incoming = sigIn;
      sendData = (d) => sig.sink.add(jsonEncode({'type': 'msg', 'data': d}));
      _sendRec = (rec) => sendData({'t': 'rec', 'd': b64(rec)});
    } else {
      sig.sink.add(jsonEncode({'type': 'relay_request'}));
      Map<String, dynamic> grant;
      while (true) {
        grant = await nextOn(sigIn, 'a relay');
        if (grant['type'] == 'relay_grant') break;
        if (grant['type'] == 'error') refused(grant); // the desktop's challenge over Signal is not for us
      }
      final rw = await open(relayUrlFor(cred.signalUrl), 'the relay');
      _ws = rw;
      incoming = StreamIterator<dynamic>(rw.stream);
      rw.sink.add(jsonEncode({'grant': grant['grant']}));
      final ready = await nextOn(incoming, 'the desktop to join the relay');
      if (ready['type'] != 'ready') throw RemoteException('The relay refused this phone.');
      sendData = (d) => rw.sink.add(jsonEncode(d));
      _sendRec = (rec) => rw.sink.add(rec);
    }

    // mutual authentication; the desktop's challenge arrives once it sees us join
    final d1 = await read('the desktop');
    if (d1['t'] != 'challenge') throw RemoteException('Unexpected reply from the desktop.');
    final ch = d1['c'] as Map<String, dynamic>;
    final eph = await Ephemeral.generate();
    final hostEph = unb64(ch['eph'] as String);
    final binding = Binding(eph.publicKey, hostEph);
    final id = await DeviceIdentity.fromSeed(unb64(cred.deviceSeed));
    sendData({'t': 'auth', 'a': await clientAuth(id, ticket, ch['nonce'] as String, binding)});
    final d2 = await read('the desktop');
    if (d2['t'] == 'refused') throw RemoteException('The desktop refused this phone.');
    if (d2['t'] != 'host_auth') throw RemoteException('Unexpected reply from the desktop.');
    await clientFinish(unb64(cred.hostFp), ch['nonce'] as String, ticket, binding, d2['a'] as Map<String, dynamic>);
    _chan = await eph.establish(hostEph);
    lastError = null;
    connectCount++;
    _backoff.reset();
    _pathFailures = 0;
    _set(LinkState.online);

    // While relayed, Signal stays open only to tell us about revocation: a close there ends the session too.
    if (relay || direct) {
      unawaited(sigIn.moveNext().then((_) => _endSession(), onError: (_) => _endSession()));
    }

    final done = Completer<void>();
    void onRecord(String d) {
      _inbox = _inbox.then((_) => _onRecord(d)).catchError((Object e) {
        if (!done.isCompleted) done.completeError(e);
      });
    }

    while (await incoming.moveNext()) {
      final cur = incoming.current;
      if (cur is String) {
        final msg = jsonDecode(cur) as Map<String, dynamic>;
        if (msg['type'] == 'error' || msg['type'] == 'closed') break;
        if (!relay && !direct && msg['type'] == 'msg' && msg['data']?['t'] == 'rec') onRecord(msg['data']['d'] as String);
      } else if ((relay || direct) && cur is List<int>) {
        onRecord(b64(Uint8List.fromList(cur)));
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
      if (!_events.isClosed) _events.add(Map<String, dynamic>.from(j['event'] as Map));
    }
  }

  Future<RpcResult> rpc(String method, String path, [Object? body, Duration timeout = const Duration(seconds: 30)]) async {
    final chan = _chan;
    final send = _sendRec;
    if (state != LinkState.online || chan == null || send == null) throw RemoteException('Not connected to your desktop.');
    final id = ++_nextId;
    final c = Completer<RpcResult>();
    _pending[id] = c;
    final payload = utf8.encode(jsonEncode({'id': id, 'method': method, 'path': path, 'body': ?body}));
    final rec = await chan.seal(Frame(Channel.rpc, Uint8List.fromList(payload)).encode());
    send(rec);
    return c.future.timeout(timeout, onTimeout: () {
      _pending.remove(id);
      throw RemoteException('The desktop did not answer.');
    });
  }

  /// Close whatever carries the records (relay or Signal socket, or the direct channel).
  void _endSession() {
    try {
      _ws?.sink.close();
    } catch (_) {}
    final d = _direct;
    if (d != null) unawaited(d.close());
  }

  void _teardown() {
    _chan = null;
    _endSession();
    _direct = null;
    _ws = null;
    try {
      _sig?.sink.close();
    } catch (_) {}
    _sig = null;
    _sendRec = null;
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
