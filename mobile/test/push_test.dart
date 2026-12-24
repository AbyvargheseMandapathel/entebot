import 'dart:convert';
import 'package:kochukunj_mobile/net/credentials.dart';
import 'package:kochukunj_mobile/net/push.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

void main() {
  const cred = Credentials(accountUrl: 'https://account.example.com', signalUrl: 'wss://signal.example.com/signal', session: 'sess',
      deviceId: 'd', hostId: 'h', hostPub: 'p', hostFp: 'f', deviceSeed: 's');

  test('registers the token with the phone session', () async {
    late http.Request seen;
    final ok = await Push.putToken(cred, 'fcm-token', client: MockClient((r) async { seen = r; return http.Response('', 204); }));
    expect(ok, isTrue);
    expect(seen.method, 'PUT');
    expect(seen.url.toString(), 'https://account.example.com/v1/push/token');
    expect(seen.headers['authorization'], 'Bearer sess');
    expect(jsonDecode(seen.body), {'token': 'fcm-token'});
  });

  test('a null token turns notifications off, and failures are reported, not thrown', () async {
    late http.Request seen;
    await Push.putToken(cred, null, client: MockClient((r) async { seen = r; return http.Response('', 204); }));
    expect(jsonDecode(seen.body), {'token': null});
    expect(await Push.putToken(cred, 't', client: MockClient((r) async => http.Response('sign in', 401))), isFalse);
    expect(await Push.putToken(cred, 't', client: MockClient((r) async => throw Exception('offline'))), isFalse);
  });
}
