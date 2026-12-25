// The reconnect logic, with a fake network and a fake account server: no real sockets needed.
import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'package:kochukunj_mobile/net/backoff.dart';
import 'package:kochukunj_mobile/net/connection.dart';
import 'package:kochukunj_mobile/net/credentials.dart';
import 'package:kochukunj_mobile/net/network.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';

class FakeNetwork implements NetworkWatcher {
  bool online;
  final _c = StreamController<bool>.broadcast();
  FakeNetwork({this.online = true});
  @override
  Future<bool> isOnline() async => online;
  @override
  Stream<bool> get changes => _c.stream;
  void emit(bool up) {
    online = up;
    _c.add(up);
  }
}

const cred = Credentials(
  accountUrl: 'https://acct.example', signalUrl: 'wss://sig.example/signal', session: 's', deviceId: 'd',
  hostId: 'h', hostPub: 'p', hostFp: 'f', deviceSeed: 'AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE',
);

void main() {
  relayAddressTests();
  group('Backoff', () {
    test('doubles up to the ceiling and resets', () {
      final b = Backoff(min: const Duration(seconds: 1), max: const Duration(seconds: 8), jitter: 0);
      expect([for (var i = 0; i < 6; i++) b.next().inSeconds], [1, 2, 4, 8, 8, 8]);
      b.reset();
      expect(b.next().inSeconds, 1);
    });

    test('jitter only ever adds, and stays within its bound', () {
      final b = Backoff(min: const Duration(seconds: 10), max: const Duration(seconds: 10), jitter: 0.2, random: Random(7));
      for (var i = 0; i < 50; i++) {
        final ms = b.next().inMilliseconds;
        expect(ms, inInclusiveRange(10000, 12000));
      }
    });
  });

  group('RemoteConnection', () {
    test('makes no attempts while there is no network, then tries as soon as one appears', () async {
      var calls = 0;
      final net = FakeNetwork(online: false);
      final conn = RemoteConnection(cred, network: net, netDebounce: const Duration(milliseconds: 20),
          backoff: Backoff(min: const Duration(seconds: 5), max: const Duration(seconds: 5), jitter: 0),
          client: MockClient((r) async { calls++; return http.Response('{}', 500); }));
      addTearDown(conn.close);
      conn.start();
      await Future<void>.delayed(const Duration(milliseconds: 200));
      expect(calls, 0, reason: 'nothing to try without a network');
      expect(conn.state, LinkState.offline);
      expect(conn.lastError, contains('No network'));

      net.emit(true);
      await Future<void>.delayed(const Duration(milliseconds: 300));
      expect(calls, 1, reason: 'a network appeared, so it tries now and does not wait for the 30 s idle check');
    });

    test('a network change cuts a long back-off short', () async {
      final times = <DateTime>[];
      final net = FakeNetwork();
      final conn = RemoteConnection(cred, network: net, netDebounce: const Duration(milliseconds: 20),
          backoff: Backoff(min: const Duration(seconds: 30), max: const Duration(seconds: 30), jitter: 0),
          client: MockClient((r) async { times.add(DateTime.now()); return http.Response('{}', 500); }));
      addTearDown(conn.close);
      conn.start();
      await Future<void>.delayed(const Duration(milliseconds: 200));
      expect(times.length, 1, reason: 'one failed attempt, now waiting 30 s');
      net.emit(true); // Wi-Fi to mobile data
      await Future<void>.delayed(const Duration(milliseconds: 300));
      expect(times.length, 2, reason: 'the change must not wait out the back-off');
    });

    test('retry now and app resume also skip the wait; repeated network events act once', () async {
      var calls = 0;
      final net = FakeNetwork();
      final conn = RemoteConnection(cred, network: net, netDebounce: const Duration(milliseconds: 80),
          backoff: Backoff(min: const Duration(seconds: 30), max: const Duration(seconds: 30), jitter: 0),
          client: MockClient((r) async { calls++; return http.Response('{}', 500); }));
      addTearDown(conn.close);
      conn.start();
      await Future<void>.delayed(const Duration(milliseconds: 150));
      expect(calls, 1);
      conn.reconnectNow();
      await Future<void>.delayed(const Duration(milliseconds: 150));
      expect(calls, 2, reason: 'Retry now');
      await conn.onResumed();
      await Future<void>.delayed(const Duration(milliseconds: 150));
      expect(calls, 3, reason: 'coming back to the app while offline retries at once');
      for (var i = 0; i < 5; i++) { net.emit(i.isEven); } // a burst of flapping events
      net.emit(true);
      await Future<void>.delayed(const Duration(milliseconds: 400));
      expect(calls, 4, reason: 'the burst counts as one change');
    });

    test('backs off between attempts when nothing helps', () async {
      final times = <DateTime>[];
      final conn = RemoteConnection(cred, network: FakeNetwork(),
          backoff: Backoff(min: const Duration(milliseconds: 100), max: const Duration(milliseconds: 400), jitter: 0),
          client: MockClient((r) async { times.add(DateTime.now()); return http.Response('{}', 502); }));
      addTearDown(conn.close);
      conn.start();
      await Future<void>.delayed(const Duration(milliseconds: 1100));
      final gaps = [for (var i = 1; i < times.length; i++) times[i].difference(times[i - 1]).inMilliseconds];
      expect(gaps.length, greaterThanOrEqualTo(3), reason: '$gaps');
      expect(gaps[1], greaterThan(gaps[0] + 50), reason: 'growing: $gaps');
      expect(gaps.every((g) => g < 700), true, reason: 'capped: $gaps');
    });

    test('in the background it stops calling, and coming back connects at once', () async {
      var calls = 0;
      final net = FakeNetwork();
      final conn = RemoteConnection(cred, network: net, netDebounce: const Duration(milliseconds: 10), awayAfter: const Duration(milliseconds: 200),
          backoff: Backoff(min: const Duration(milliseconds: 50), max: const Duration(milliseconds: 50), jitter: 0),
          client: MockClient((r) async { calls++; return http.Response('{}', 500); }));
      addTearDown(conn.close);
      conn.start();
      conn.onPaused();
      await Future<void>.delayed(const Duration(milliseconds: 60));
      await conn.onResumed(); // only a moment away
      await Future<void>.delayed(const Duration(milliseconds: 300));
      final before = calls;
      expect(before, greaterThan(2), reason: 'a short absence changes nothing');
      conn.onPaused();
      await Future<void>.delayed(const Duration(milliseconds: 300));
      final away = calls;
      net.emit(true); // a network change must not wake a hosted server either
      await Future<void>.delayed(const Duration(milliseconds: 400));
      expect(calls, away, reason: 'nothing while away');
      await conn.onResumed();
      await Future<void>.delayed(const Duration(milliseconds: 100));
      expect(calls, greaterThan(away));
    });

    test('a revoked phone stops trying and says so', () async {
      var calls = 0;
      final conn = RemoteConnection(cred, network: FakeNetwork(), backoff: Backoff(min: const Duration(milliseconds: 50), max: const Duration(milliseconds: 50), jitter: 0),
          client: MockClient((r) async { calls++; return http.Response(jsonEncode({}), 401); }));
      addTearDown(conn.close);
      conn.start();
      await Future<void>.delayed(const Duration(milliseconds: 400));
      expect(conn.state, LinkState.unpaired);
      expect(calls, 1, reason: 'no point retrying a revoked phone');
      conn.reconnectNow();
      await Future<void>.delayed(const Duration(milliseconds: 200));
      expect(calls, 1);
    });
  });
}

void relayAddressTests() {
  group('relayUrlFor', () {
    test('swaps the signal path for the relay path', () {
      expect(relayUrlFor('wss://sig.example/signal'), 'wss://sig.example/relay');
      expect(relayUrlFor('ws://127.0.0.1:8789/signal'), 'ws://127.0.0.1:8789/relay');
      expect(relayUrlFor('wss://sig.example/'), 'wss://sig.example/relay');
    });
  });
}
