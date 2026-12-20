import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:web_socket_channel/web_socket_channel.dart';
import '../protocol/auth.dart';
import '../protocol/codec.dart';
import '../protocol/frame.dart';
import '../protocol/secure.dart';
import 'credentials.dart';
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
class RemoteConnection extends ChangeNotifier {
  final Credentials cred;
  final http.Client _http;
  RemoteConnection(this.cred, {http.Client? client}) : _http = client ?? http.Client();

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

  void start() => _loop();

  Future<void> _loop() async {
    var wait = 1;
    while (!_closed) {
      final t0 = DateTime.now();
      try {
        _set(LinkState.connecting);
        await _connect();
      } catch (e) {
        lastError = e is RemoteException ? e.message : 'Cannot reach your desktop.';
      }
      _teardown();
      if (_closed) return;
      if (state != LinkState.unpaired) _set(LinkState.offline);
      if (state == LinkState.unpaired) return;
      if (DateTime.now().difference(t0).inSeconds > 60) wait = 1;
      await Future.delayed(Duration(seconds: wait));
      wait = min(wait * 2, 60);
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

    final ws = WebSocketChannel.connect(Uri.parse(cred.signalUrl));
    _ws = ws;
    await ws.ready;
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

  Future<RpcResult> rpc(String method, String path, [Object? body]) async {
    final chan = _chan;
    final ws = _ws;
    if (state != LinkState.online || chan == null || ws == null) throw RemoteException('Not connected to your desktop.');
    final id = ++_nextId;
    final c = Completer<RpcResult>();
    _pending[id] = c;
    final payload = utf8.encode(jsonEncode({'id': id, 'method': method, 'path': path, 'body': ?body}));
    final rec = await chan.seal(Frame(Channel.rpc, Uint8List.fromList(payload)).encode());
    ws.sink.add(jsonEncode({'type': 'msg', 'data': {'t': 'rec', 'd': b64(rec)}}));
    return c.future.timeout(const Duration(seconds: 30), onTimeout: () {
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
    _teardown();
    await _events.close();
  }
}
