import 'dart:convert';
import 'dart:typed_data';

/// base64url without padding, as the Rust side writes it.
String b64(List<int> b) => base64Url.encode(b).replaceAll('=', '');
Uint8List unb64(String s) => base64Url.decode(base64Url.normalize(s));

String hex(List<int> b) => b.map((x) => x.toRadixString(16).padLeft(2, '0')).join();

bool sameBytes(List<int> a, List<int> b) {
  if (a.length != b.length) return false;
  var d = 0;
  for (var i = 0; i < a.length; i++) {
    d |= a[i] ^ b[i];
  }
  return d == 0;
}
