import 'dart:convert';
import 'package:kochukunj_mobile/net/pairing.dart';
import 'package:kochukunj_mobile/protocol/auth.dart';
import 'package:kochukunj_mobile/protocol/codec.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

String link(String f, {String a = 'https://acct.example', String sg = 'wss://sig.example/signal'}) => 'kochukunj://pair?a=${Uri.encodeComponent(a)}&s=${Uri.encodeComponent(sg)}&c=CODE&h=HOST&f=$f';

void main() {
  final hostPub = List<int>.generate(32, (i) => i + 1);

  test('parse rejects anything that is not a complete KochuKunj pairing link', () {
    expect(() => PairingLink.parse('https://evil.example'), throwsA(isA<PairingException>()));
    expect(() => PairingLink.parse('kochukunj://pair?a=x'), throwsA(isA<PairingException>()));
    expect(() => PairingLink.parse('kochukunj://pair?a=ftp%3A%2F%2Fx&s=wss%3A%2F%2Fy&c=1&h=2&f=3'), throwsA(isA<PairingException>()));
    final l = PairingLink.parse(link('FP'));
    expect((l.accountUrl, l.signalUrl, l.code, l.hostId), ('https://acct.example', 'wss://sig.example/signal', 'CODE', 'HOST'));
  });

  test('release builds refuse cleartext servers; debug builds allow them', () {
    for (final bad in [link('F', a: 'http://acct.example'), link('F', sg: 'ws://sig.example/signal'), link('F', a: 'http://10.0.2.2:8788', sg: 'ws://10.0.2.2:8789/signal')]) {
      expect(() => PairingLink.parse(bad, allowInsecure: false), throwsA(predicate((e) => e.toString().contains('unencrypted'))), reason: bad);
      expect(PairingLink.parse(bad, allowInsecure: true).code, 'CODE');
    }
    expect(PairingLink.parse(link('F'), allowInsecure: false).signalUrl, startsWith('wss://'));
    expect(() => PairingLink.parse(link('F', a: 'https://'), allowInsecure: true), throwsA(isA<PairingException>()), reason: 'no host');
  });

  test('pairing pins the host key when it matches the QR fingerprint', () async {
    final fp = b64(await fingerprint(hostPub));
    final client = MockClient((r) async {
      expect(r.url.path, '/v1/pair/redeem');
      final body = jsonDecode(r.body) as Map;
      expect(body['code'], 'CODE');
      expect(unb64(body['device_pub']).length, 32);
      return http.Response(jsonEncode({'session': 's', 'device_id': 'd1', 'host': {'host_id': 'HOST', 'host_pub': b64(hostPub), 'host_fp': fp}}), 200);
    });
    final c = await pair(PairingLink.parse(link(fp)), 'Pixel', client: client);
    expect((c.hostId, c.deviceId, c.hostFp), ('HOST', 'd1', fp));
    expect(unb64(c.deviceSeed).length, 32);
  });

  test('a host key that does not match the QR is refused (server or middleman swapped it)', () async {
    final client = MockClient((r) async => http.Response(jsonEncode({'session': 's', 'device_id': 'd1', 'host': {'host_id': 'HOST', 'host_pub': b64(hostPub), 'host_fp': 'x'}}), 200));
    final other = b64(await fingerprint(List.filled(32, 9)));
    await expectLater(pair(PairingLink.parse(link(other)), 'Pixel', client: client), throwsA(isA<PairingException>()));
  });

  test('a used or expired code gives a clear message', () async {
    final client = MockClient((r) async => http.Response('', 401));
    await expectLater(pair(PairingLink.parse(link('FP')), 'Pixel', client: client), throwsA(predicate((e) => e.toString().contains('already used'))));
  });
}
