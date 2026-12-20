import 'dart:typed_data';

/// The four ordered channels. Only rpc and events are used by v1.
enum Channel { rpc, events, files, desktop }

const maxPayload = 1 << 20;

class Frame {
  final Channel channel;
  final Uint8List payload;
  Frame(this.channel, this.payload);

  /// `[channel u8][len u32 BE][payload]`
  Uint8List encode() {
    if (payload.length > maxPayload) throw const FormatException('payload too large');
    final out = Uint8List(5 + payload.length);
    out[0] = channel.index;
    ByteData.sublistView(out).setUint32(1, payload.length);
    out.setRange(5, out.length, payload);
    return out;
  }

  /// A record holds exactly one frame.
  static Frame decode(Uint8List b) {
    if (b.length < 5) throw const FormatException('short frame');
    if (b[0] >= Channel.values.length) throw FormatException('unknown channel ${b[0]}');
    final len = ByteData.sublistView(b).getUint32(1);
    if (len > maxPayload || b.length != 5 + len) throw const FormatException('bad length');
    return Frame(Channel.values[b[0]], Uint8List.fromList(b.sublist(5)));
  }
}
