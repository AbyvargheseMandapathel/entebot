import 'dart:convert';
import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';
import 'codec.dart';

class AuthException implements Exception {
  final String message;
  AuthException(this.message);
  @override
  String toString() => message;
}

/// The phone's long-term identity. The 32-byte seed lives in the Android Keystore-backed store.
class DeviceIdentity {
  final List<int> seed;
  final Uint8List publicKey;
  final SimpleKeyPair _pair;
  DeviceIdentity._(this.seed, this.publicKey, this._pair);

  static final _ed = Ed25519();

  static Future<DeviceIdentity> fromSeed(List<int> seed) async {
    final pair = await _ed.newKeyPairFromSeed(seed);
    final pub = (await pair.extractPublicKey()).bytes;
    return DeviceIdentity._(seed, Uint8List.fromList(pub), pair);
  }

  Future<List<int>> sign(List<int> msg) async => (await _ed.sign(msg, keyPair: _pair)).bytes;
}

Future<Uint8List> fingerprint(List<int> publicKey) async => Uint8List.fromList((await Sha256().hash(publicKey)).bytes);

/// Both transport keys (32 bytes each): the phone's and the host's ephemeral X25519 public keys.
class Binding {
  final Uint8List client, host;
  Binding(this.client, this.host);
}

enum Side { client, host }

/// Must match `transcript` in crates/remote/src/auth.rs byte for byte.
Future<Uint8List> transcript(Side side, List<int> nonce, String ticket, Binding b) async {
  final out = BytesBuilder()
    ..add(utf8.encode('kochukunj-remote-auth-v1'))
    ..addByte(side == Side.client ? 1 : 2)
    ..add(nonce)
    ..add((await Sha256().hash(utf8.encode(ticket))).bytes)
    ..add(b.client)
    ..add(b.host);
  return out.toBytes();
}

Future<Map<String, String>> clientAuth(DeviceIdentity id, String ticket, String nonceB64, Binding b) async {
  final sig = await id.sign(await transcript(Side.client, unb64(nonceB64), ticket, b));
  return {'ticket': ticket, 'device_pub': b64(id.publicKey), 'sig': b64(sig), 'eph': b64(b.client)};
}

/// Accept the host only if its key hashes to the fingerprint pinned at pairing.
Future<void> clientFinish(Uint8List pinnedFp, String nonceB64, String ticket, Binding b, Map<String, dynamic> hostAuth) async {
  final hostPub = unb64(hostAuth['host_pub'] as String);
  if (!sameBytes(await fingerprint(hostPub), pinnedFp)) throw AuthException('host key does not match the pinned fingerprint');
  final ok = await Ed25519().verify(
    await transcript(Side.host, unb64(nonceB64), ticket, b),
    signature: Signature(unb64(hostAuth['sig'] as String), publicKey: SimplePublicKey(hostPub, type: KeyPairType.ed25519)),
  );
  if (!ok) throw AuthException('bad host signature');
}
