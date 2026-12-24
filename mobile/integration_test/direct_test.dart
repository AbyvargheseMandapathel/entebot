// The real WebRTC stack against the real Rust host, on this computer (the plugin needs a native platform, so this does
// not run under plain `flutter test`). Not yet run: no device was available when this was written.
//   cargo run -p kochukunj-remote-host --example devstack            (copy the PAIR link it prints, it works once)
//   flutter test integration_test/direct_test.dart -d <android device or emulator> --dart-define-from-file=link.json
// (On the emulator, make devstack's phone address 10.0.2.2 and set KOCHUKUNJ_RTC_BIND on the host to its LAN address.)
// where link.json is {"KOCHUKUNJ_LINK": "kochukunj://pair?..."}.
import 'package:kochukunj_mobile/net/connection.dart';
import 'package:kochukunj_mobile/net/direct.dart';
import 'package:kochukunj_mobile/net/network.dart';
import 'package:kochukunj_mobile/net/pairing.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';

const link = String.fromEnvironment('KOCHUKUNJ_LINK');

class _Online implements NetworkWatcher {
  @override
  Future<bool> isOnline() async => true;
  @override
  Stream<bool> get changes => const Stream.empty();
}

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  testWidgets('connects over a direct WebRTC channel and calls the API', (tester) async {
    final creds = await pair(PairingLink.parse(link), 'Test phone');
    final conn = RemoteConnection(creds, network: _Online(), directDialer: FlutterWebRtcDialer.new)..start();
    addTearDown(conn.close);
    final end = DateTime.now().add(const Duration(seconds: 30));
    while (conn.state != LinkState.online) {
      if (DateTime.now().isAfter(end)) fail('not online: ${conn.lastError}');
      await tester.runAsync(() => Future.delayed(const Duration(milliseconds: 200)));
    }
    expect(conn.viaDirect, true, reason: 'the direct path should have opened');
    final r = await tester.runAsync(() => conn.rpc('GET', '/api/agents'));
    expect(r!.status, 200);
    expect((r.body as List).first['name'], 'Aria');
    final v = await tester.runAsync(() => conn.rpc('GET', '/api/vault'));
    expect(v!.status, 403);
  });
}
