import 'dart:convert';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';

/// Everything a paired phone keeps. Stored in Android Keystore-backed secure storage.
class Credentials {
  final String accountUrl, signalUrl, session, deviceId, hostId, hostPub, hostFp, deviceSeed;
  const Credentials({
    required this.accountUrl, required this.signalUrl, required this.session, required this.deviceId,
    required this.hostId, required this.hostPub, required this.hostFp, required this.deviceSeed,
  });

  Map<String, String> toJson() => {
        'accountUrl': accountUrl, 'signalUrl': signalUrl, 'session': session, 'deviceId': deviceId,
        'hostId': hostId, 'hostPub': hostPub, 'hostFp': hostFp, 'deviceSeed': deviceSeed,
      };

  factory Credentials.fromJson(Map<String, dynamic> j) => Credentials(
        accountUrl: j['accountUrl'], signalUrl: j['signalUrl'], session: j['session'], deviceId: j['deviceId'],
        hostId: j['hostId'], hostPub: j['hostPub'], hostFp: j['hostFp'], deviceSeed: j['deviceSeed'],
      );
}

class CredentialStore {
  static const _key = 'kochukunj.credentials.v1';
  final _s = const FlutterSecureStorage();

  Future<Credentials?> load() async {
    final raw = await _s.read(key: _key);
    if (raw == null) return null;
    try {
      return Credentials.fromJson(jsonDecode(raw) as Map<String, dynamic>);
    } catch (_) {
      await _s.delete(key: _key);
      return null;
    }
  }

  Future<void> save(Credentials c) => _s.write(key: _key, value: jsonEncode(c.toJson()));
  Future<void> clear() => _s.delete(key: _key);
}
