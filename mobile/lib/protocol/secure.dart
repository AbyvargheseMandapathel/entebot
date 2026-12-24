import 'dart:typed_data';
import 'package:cryptography/cryptography.dart';

class SecureException implements Exception {
  final String message;
  SecureException(this.message);
  @override
  String toString() => message;
}

/// Phone-side ephemeral X25519 key.
class Ephemeral {
  final SimpleKeyPair _pair;
  final Uint8List publicKey;
  Ephemeral._(this._pair, this.publicKey);

  static Future<Ephemeral> generate() async => _from(await X25519().newKeyPair());

  /// Fixed key for cross-language test vectors only.
  static Future<Ephemeral> fromSeed(List<int> seed) async => _from(await X25519().newKeyPairFromSeed(seed));

  static Future<Ephemeral> _from(SimpleKeyPair p) async => Ephemeral._(p, Uint8List.fromList((await p.extractPublicKey()).bytes));

  /// Phone is always the client: it sends with the first derived key and receives with the second.
  Future<SecureChannel> establish(Uint8List hostPublic) async {
    final shared = await X25519().sharedSecretKey(keyPair: _pair, remotePublicKey: SimplePublicKey(hostPublic, type: KeyPairType.x25519));
    final secret = await shared.extractBytes();
    if (secret.every((x) => x == 0)) throw SecureException('bad peer key'); // low-order point
    final info = <int>[...'kochukunj-remote-e2e-v1'.codeUnits, ...publicKey, ...hostPublic];
    final okm = await (await Hkdf(hmac: Hmac.sha256(), outputLength: 64).deriveKey(secretKey: shared, nonce: const [], info: info)).extractBytes();
    return SecureChannel._(SecretKey(okm.sublist(0, 32)), SecretKey(okm.sublist(32)));
  }
}

/// ChaCha20-Poly1305, counter nonces, strictly ordered. Matches crates/remote/src/secure.rs.
class SecureChannel {
  final SecretKey _send, _recv;
  int _sendN = 0, _recvN = 0;
  final _aead = Chacha20.poly1305Aead();
  SecureChannel._(this._send, this._recv);

  static List<int> _nonce(int n) {
    final b = ByteData(12)..setUint64(4, n);
    return b.buffer.asUint8List();
  }

  Future<Uint8List> seal(List<int> plain) async {
    final box = await _aead.encrypt(plain, secretKey: _send, nonce: _nonce(_sendN++));
    return Uint8List.fromList([...box.cipherText, ...box.mac.bytes]);
  }

  Future<Uint8List> open(List<int> record) async {
    if (record.length < 16) throw SecureException('short record');
    final box = SecretBox(record.sublist(0, record.length - 16), nonce: _nonce(_recvN), mac: Mac(record.sublist(record.length - 16)));
    try {
      final pt = await _aead.decrypt(box, secretKey: _recv);
      _recvN++; // only advances on success
      return Uint8List.fromList(pt);
    } on SecretBoxAuthenticationError {
      throw SecureException('record failed authentication, was replayed or out of order');
    }
  }
}
