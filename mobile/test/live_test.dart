// Runs the real app code against the real Rust stack. Skipped unless KOCHUKUNJ_LINK is set:
//   cargo run -p kochukunj-remote-host --example devstack   (copy the PAIR link it prints)
//   flutter test test/live_test.dart --dart-define=KOCHUKUNJ_LINK="kochukunj://pair?..."
import 'package:kochukunj_mobile/net/connection.dart';
import 'package:kochukunj_mobile/net/network.dart';
import 'package:kochukunj_mobile/net/pairing.dart';
import 'package:flutter_test/flutter_test.dart';

const link = String.fromEnvironment('KOCHUKUNJ_LINK');

void main() {
  test('pair, connect, call the API, get events, refused routes', () async {
    final creds = await pair(PairingLink.parse(link), 'Test phone');
    final conn = RemoteConnection(creds, network: _Online())..start();
    addTearDown(conn.close);

    await _until(() => conn.state == LinkState.online, 'online (${conn.lastError})');

    final agents = await conn.rpc('GET', '/api/agents');
    expect(agents.status, 200);
    expect((agents.body as List).first['name'], 'Aria');
    final id = (agents.body as List).first['id'] as String;

    // an event arrives, decrypted, after a message is sent from the phone
    final got = conn.events.firstWhere((e) => e['type'] == 'message' && e['role'] == 'user').timeout(const Duration(seconds: 10));
    final sent = await conn.rpc('POST', '/api/agents/$id/messages', {'text': 'hello from the phone'});
    expect(sent.status, 202);
    expect((await got)['text'], 'hello from the phone');

    final hist = await conn.rpc('GET', '/api/agents/$id/messages');
    expect((hist.body as List).any((m) => m['text'] == 'hello from the phone'), true);

    for (final p in ['/api/vault', '/api/credentials', '/api/agents/../vault']) {
      expect((await conn.rpc('GET', p)).status, 403, reason: p);
    }
    expect((await conn.rpc('POST', '/api/agents', {'name': 'x'})).status, 403);

    expect((await conn.rpc('POST', '/api/emergency/stop', {})).status, 204);
    expect((await conn.rpc('GET', '/api/emergency')).body['stopped'], true);
    expect((await conn.rpc('POST', '/api/emergency/resume', {})).status, 204);
    expect(conn.viaRelay, false);

    // the same phone again, this time over the encrypted relay
    final rel = RemoteConnection(creds, network: _Online(), forceRelay: true)..start();
    addTearDown(rel.close);
    await _until(() => rel.state == LinkState.online, 'online over the relay (${rel.lastError})');
    expect(rel.viaRelay, true);
    final viaRelay = await rel.rpc('GET', '/api/agents');
    expect((viaRelay.body as List).first['name'], 'Aria');
    expect((await rel.rpc('GET', '/api/vault')).status, 403);
    final seen = rel.events.firstWhere((e) => e['type'] == 'message' && e['text'] == 'relayed').timeout(const Duration(seconds: 10));
    expect((await rel.rpc('POST', '/api/agents/$id/messages', {'text': 'relayed'})).status, 202);
    expect((await seen)['role'], 'user');
  }, skip: link.isEmpty ? 'set KOCHUKUNJ_LINK to run against the Rust dev stack' : null, timeout: const Timeout(Duration(seconds: 60)));
}

Future<void> _until(bool Function() ok, String what) async {
  final end = DateTime.now().add(const Duration(seconds: 20));
  while (!ok()) {
    if (DateTime.now().isAfter(end)) fail('timed out waiting for $what');
    await Future.delayed(const Duration(milliseconds: 100));
  }
}

class _Online implements NetworkWatcher {
  @override
  Future<bool> isOnline() async => true;
  @override
  Stream<bool> get changes => const Stream.empty();
}
