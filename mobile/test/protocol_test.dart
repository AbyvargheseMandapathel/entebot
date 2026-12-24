// Checks the Dart protocol against vectors printed by the Rust crate
// (cargo run -p kochukunj-remote --example vectors).
import 'dart:convert';
import 'dart:typed_data';
import 'package:kochukunj_mobile/protocol/auth.dart';
import 'package:kochukunj_mobile/protocol/codec.dart';
import 'package:kochukunj_mobile/protocol/frame.dart';
import 'package:kochukunj_mobile/protocol/secure.dart';
import 'package:flutter_test/flutter_test.dart';

const v = {
  'device_secret': 'AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE',
  'device_public': 'iojj3XQJ8ZX9UtstPLpdcspnCb8dlBIb83SIAbQPb1w',
  'device_fp': 'NHUPmL1Z_PyUbaRaqr6TO-FUpLUJThxKv0KGZQXzyX4',
  'nonce': 'AwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwMDAwM',
  'client_sig': '2AvHZypZmiXbYc1wIdC7XpFX7gvIskxAsCfmqzV39FI7KEvgvG4j9mzvyo9tzy-C5N0ajB7QZiOF4nlFAHv9Bg',
  'frame_hex': '00000000087b226964223a317d',
};

void main() {
  test('identity, fingerprint and transcript signature equal the Rust output', () async {
    final id = await DeviceIdentity.fromSeed(unb64(v['device_secret']!));
    expect(b64(id.publicKey), v['device_public']);
    expect(b64(await fingerprint(id.publicKey)), v['device_fp']);
    final auth = await clientAuth(id, 'ticket.abc.def', v['nonce']!, Binding(Uint8List.fromList(List.filled(32, 4)), Uint8List.fromList(List.filled(32, 2))));
    expect(auth['sig'], v['client_sig']); // Ed25519 is deterministic, so this must match exactly
  });

  test('frames match the Rust encoding and reject bad input', () {
    final f = Frame(Channel.rpc, Uint8List.fromList(utf8.encode('{"id":1}')));
    expect(hex(f.encode()), v['frame_hex']);
    expect(Frame.decode(f.encode()).payload, f.payload);
    expect(() => Frame.decode(Uint8List.fromList([9, 0, 0, 0, 0])), throwsFormatException);
    expect(() => Frame.decode(Uint8List.fromList([0, 0, 0, 0, 5, 1])), throwsFormatException);
  });

  test('secure channel interoperates with the Rust implementation', () async {
    const e2e = {
      'client_pub': 'UKYUCbHd0DJemxa3AOcZ6XcsBwALG9d4bpB8ZT0gSV0',
      'host_pub': '9bLW5g-Ud-MQwpgtqqbJE2wQihd3xZR-RI-jfWgXRVc',
      'from_host': '-QUc31YftozscFqwmZsTjKSQFXcLYBxZQQ6NzKVIeA',
      'from_host_2': 'dffi58qPApWjW1ZA6rGARWBbJ1wfOw',
      'from_client': 'cpasiYIN_MhEMHCBcZt7t-2S_VKqiiiKFRK_qUi7ZbQ',
    };
    final phone = await Ephemeral.fromSeed(List.filled(32, 5));
    expect(b64(phone.publicKey), e2e['client_pub']);
    final ch = await phone.establish(unb64(e2e['host_pub']!));
    // what the phone sends is byte-identical to what Rust's client sends
    expect(b64(await ch.seal(utf8.encode('hello from phone'))), e2e['from_client']);
    // what the Rust host sends opens, in order
    expect(utf8.decode(await ch.open(unb64(e2e['from_host']!))), 'hello from host');
    await expectLater(ch.open(unb64(e2e['from_host']!)), throwsA(isA<SecureException>()), reason: 'replay');
    final tampered = unb64(e2e['from_host_2']!)..[0] ^= 1;
    await expectLater(ch.open(tampered), throwsA(isA<SecureException>()), reason: 'tamper');
    expect(utf8.decode(await ch.open(unb64(e2e['from_host_2']!))), 'second', reason: 'still in sync after a rejected record');
  });

  test('a low-order host key is refused', () async {
    final phone = await Ephemeral.generate();
    await expectLater(phone.establish(Uint8List(32)), throwsA(anything));
  });
}
