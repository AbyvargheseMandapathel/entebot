import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';
import 'package:http/http.dart' as http;
import '../protocol/auth.dart';
import '../protocol/codec.dart';
import 'credentials.dart';

class PairingException implements Exception {
  final String message;
  PairingException(this.message);
  @override
  String toString() => message;
}

/// What the desktop's QR code says. Never trust it beyond the one-use code and the pin.
class PairingLink {
  final String accountUrl, signalUrl, code, hostId, hostFp;
  PairingLink(this.accountUrl, this.signalUrl, this.code, this.hostId, this.hostFp);

  static PairingLink parse(String text) {
    final u = Uri.tryParse(text.trim());
    if (u == null || u.scheme != 'ente' || u.host != 'pair') throw PairingException('That is not an Ente pairing code.');
    final q = u.queryParameters;
    final l = PairingLink(q['a'] ?? '', q['s'] ?? '', q['c'] ?? '', q['h'] ?? '', q['f'] ?? '');
    if ([l.accountUrl, l.signalUrl, l.code, l.hostId, l.hostFp].any((x) => x.isEmpty)) throw PairingException('The pairing code is incomplete.');
    final a = Uri.tryParse(l.accountUrl), s = Uri.tryParse(l.signalUrl);
    if (a == null || !['http', 'https'].contains(a.scheme) || s == null || !['ws', 'wss'].contains(s.scheme)) throw PairingException('The pairing code has a bad address.');
    return l;
  }
}

/// Redeem the code, check the host key against the fingerprint in the QR, and keep the pin.
Future<Credentials> pair(PairingLink link, String deviceName, {http.Client? client}) async {
  final c = client ?? http.Client();
  final seed = Uint8List.fromList(List.generate(32, (_) => Random.secure().nextInt(256)));
  final id = await DeviceIdentity.fromSeed(seed);
  final res = await c.post(Uri.parse('${link.accountUrl}/v1/pair/redeem'),
      headers: {'content-type': 'application/json'},
      body: jsonEncode({'code': link.code, 'device_pub': b64(id.publicKey), 'device_name': deviceName}));
  if (res.statusCode != 200) {
    throw PairingException(res.statusCode == 401 ? 'This code was already used or has expired. Show a new one on the desktop.' : 'Pairing failed (${res.statusCode}).');
  }
  final j = jsonDecode(res.body) as Map<String, dynamic>;
  final host = j['host'] as Map<String, dynamic>;
  final hostFp = await fingerprint(unb64(host['host_pub'] as String));
  final pinned = unb64(link.hostFp);
  if (!sameBytes(hostFp, pinned) || host['host_id'] != link.hostId) {
    throw PairingException('The desktop key does not match the code. Pairing was cancelled.');
  }
  return Credentials(
    accountUrl: link.accountUrl, signalUrl: link.signalUrl, session: j['session'], deviceId: j['device_id'],
    hostId: link.hostId, hostPub: host['host_pub'], hostFp: b64(pinned), deviceSeed: b64(seed),
  );
}
