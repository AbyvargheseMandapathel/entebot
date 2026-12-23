import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';
import 'package:web_socket_channel/web_socket_channel.dart';
import '../protocol/codec.dart';
import 'direct.dart';

/// What can carry one session to the desktop. The session is the same on every path: a JSON handshake, then
/// encrypted records. Only the wrapping differs:
/// - [SignalCarrier]: through Signal itself, every message wrapped as `{type: msg, data}`, records in base64;
/// - [RawCarrier]: the encrypted relay or a direct WebRTC channel, JSON as is and records as binary messages.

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

/// Signal or the relay said no. `host_unavailable` means the desktop is offline.
Never refused(Map<String, dynamic> m) =>
    throw m['code'] == 'host_unavailable' ? HostOffline() : RemoteException('The server refused this phone (${m['code']}).');

/// Reads the messages of one socket or channel in order, with a time limit for each JSON message.
class Inbox {
  final StreamIterator<dynamic> it;
  Inbox(Stream<dynamic> s) : it = StreamIterator<dynamic>(s);

  /// The next text message, as JSON. Binary messages are skipped.
  Future<Map<String, dynamic>> next(String what) async {
    while (true) {
      if (!await it.moveNext().timeout(const Duration(seconds: 15), onTimeout: () => throw RemoteException('Timed out waiting for $what.'))) {
        throw RemoteException('The connection closed while waiting for $what.');
      }
      if (it.current is String) return jsonDecode(it.current as String) as Map<String, dynamic>;
    }
  }

  /// Waits for the message of [type], failing on an error from the server. Other messages are not for us.
  Future<Map<String, dynamic>> until(String type, String what, {bool Function(Map<String, dynamic>)? match}) async {
    while (true) {
      final m = await next(what);
      if (m['type'] == 'error') refused(m);
      if (m['type'] == type && (match == null || match(m))) return m;
    }
  }
}

abstract class Carrier {
  /// The next handshake message from the desktop.
  Future<Map<String, dynamic>> nextData(String what);
  void sendData(Map<String, dynamic> d);
  void sendRecord(Uint8List rec);

  /// Encrypted records, in order, until the carrier closes or the server reports an error.
  Stream<Uint8List> records();
  void close();
}

class SignalCarrier implements Carrier {
  final WebSocketChannel ws;
  final Inbox input;
  SignalCarrier(this.ws, this.input);

  @override
  Future<Map<String, dynamic>> nextData(String what) async {
    final j = await input.next(what);
    if (j['type'] == 'error') refused(j);
    if (j['type'] != 'msg') throw RemoteException('Unexpected reply from the desktop.');
    return Map<String, dynamic>.from(j['data'] as Map);
  }

  @override
  void sendData(Map<String, dynamic> d) => ws.sink.add(jsonEncode({'type': 'msg', 'data': d}));
  @override
  void sendRecord(Uint8List rec) => sendData({'t': 'rec', 'd': b64(rec)});

  @override
  Stream<Uint8List> records() async* {
    while (await input.it.moveNext()) {
      final cur = input.it.current;
      if (cur is! String) continue;
      final m = jsonDecode(cur) as Map<String, dynamic>;
      if (m['type'] == 'error' || m['type'] == 'closed') return;
      if (m['type'] == 'msg' && m['data']?['t'] == 'rec') yield unb64(m['data']['d'] as String);
    }
  }

  @override
  void close() {
    try {
      ws.sink.close();
    } catch (_) {}
  }
}

/// The relay and the direct channel: messages pass unchanged.
class RawCarrier implements Carrier {
  final Inbox input;
  final void Function(String) _text;
  final void Function(Uint8List) _binary;
  final void Function() _close;
  final bool relayed;
  RawCarrier._(Stream<dynamic> s, this._text, this._binary, this._close, {required this.relayed}) : input = Inbox(s);

  factory RawCarrier.direct(DirectLink link) =>
      RawCarrier._(link.messages, link.sendText, link.sendBinary, () => unawaited(link.close()), relayed: false);

  /// Present the grant on the relay socket and wait until the desktop has joined too.
  static Future<RawCarrier> relay(WebSocketChannel ws, String grant) async {
    final c = RawCarrier._(ws.stream, ws.sink.add, ws.sink.add, () {
      try {
        ws.sink.close();
      } catch (_) {}
    }, relayed: true);
    ws.sink.add(jsonEncode({'grant': grant}));
    final ready = await c.input.next('the desktop to join the relay');
    if (ready['type'] != 'ready') throw RemoteException('The relay refused this phone.');
    return c;
  }

  @override
  Future<Map<String, dynamic>> nextData(String what) async {
    final j = await input.next(what);
    if (j['type'] == 'error') refused(j);
    return j;
  }

  @override
  void sendData(Map<String, dynamic> d) => _text(jsonEncode(d));
  @override
  void sendRecord(Uint8List rec) => _binary(rec);

  @override
  Stream<Uint8List> records() async* {
    while (await input.it.moveNext()) {
      final cur = input.it.current;
      if (cur is String) {
        final m = jsonDecode(cur) as Map<String, dynamic>;
        if (m['type'] == 'error' || m['type'] == 'closed') return;
      } else if (cur is Uint8List) {
        yield cur;
      } else if (cur is List<int>) {
        yield Uint8List.fromList(cur);
      }
    }
  }

  @override
  void close() => _close();
}
