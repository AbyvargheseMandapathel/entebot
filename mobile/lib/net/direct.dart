import 'dart:async';
import 'dart:typed_data';
import 'package:flutter_webrtc/flutter_webrtc.dart';

/// An open WebRTC data channel to the desktop. Text messages are the handshake; binary messages are records.
abstract class DirectLink {
  /// `String` for text, `Uint8List` for binary. Ends when the channel or connection closes.
  Stream<dynamic> get messages;
  void sendText(String s);
  void sendBinary(Uint8List b);
  Future<void> close();
}

/// One attempt at the direct path. Kept behind an interface so the connection logic can be tested without a native
/// WebRTC stack.
abstract class DirectDialer {
  /// The offer, with all its ICE candidates gathered (the desktop expects one offer and one answer, no trickling).
  /// `iceServers` use the WebRTC shape: `{urls: [...], username, credential}`.
  Future<Map<String, dynamic>> offer(List<Map<String, dynamic>> iceServers, Duration gatherTimeout);

  /// Apply the desktop's answer and wait for the data channel to open.
  Future<DirectLink> accept(Map<String, dynamic> answer, Duration openTimeout);

  /// Give up (also after a failed attempt).
  Future<void> close();
}

class FlutterWebRtcDialer implements DirectDialer {
  RTCPeerConnection? _pc;
  RTCDataChannel? _dc;

  @override
  Future<Map<String, dynamic>> offer(List<Map<String, dynamic>> iceServers, Duration gatherTimeout) async {
    final pc = _pc = await createPeerConnection({'iceServers': iceServers, 'sdpSemantics': 'unified-plan'});
    final gathered = Completer<void>();
    pc.onIceGatheringState = (s) {
      if (s == RTCIceGatheringState.RTCIceGatheringStateComplete && !gathered.isCompleted) gathered.complete();
    };
    final dc = _dc = await pc.createDataChannel('kochukunj', RTCDataChannelInit()..ordered = true);
    await pc.setLocalDescription(await pc.createOffer());
    // Without trickle ICE the offer must carry every candidate. A slow STUN or TURN server must not stall us: after the
    // timeout we send what we have (the local candidates are always there).
    await gathered.future.timeout(gatherTimeout, onTimeout: () {});
    final d = await pc.getLocalDescription();
    if (d == null) throw StateError('no local description');
    _dc = dc;
    return {'type': d.type, 'sdp': d.sdp};
  }

  @override
  Future<DirectLink> accept(Map<String, dynamic> answer, Duration openTimeout) async {
    final pc = _pc!, dc = _dc!;
    final opened = Completer<void>();
    final out = StreamController<dynamic>();
    dc.onDataChannelState = (s) {
      if (s == RTCDataChannelState.RTCDataChannelOpen && !opened.isCompleted) opened.complete();
      if (s == RTCDataChannelState.RTCDataChannelClosed) {
        if (!opened.isCompleted) opened.completeError(StateError('the channel closed'));
        if (!out.isClosed) out.close();
      }
    };
    pc.onConnectionState = (s) {
      if (s == RTCPeerConnectionState.RTCPeerConnectionStateFailed || s == RTCPeerConnectionState.RTCPeerConnectionStateClosed) {
        if (!opened.isCompleted) opened.completeError(StateError('the connection failed'));
        if (!out.isClosed) out.close();
      }
    };
    dc.onMessage = (m) {
      if (!out.isClosed) out.add(m.isBinary ? m.binary : m.text);
    };
    await pc.setRemoteDescription(RTCSessionDescription(answer['sdp'] as String, answer['type'] as String));
    if (dc.state == RTCDataChannelState.RTCDataChannelOpen && !opened.isCompleted) opened.complete();
    await opened.future.timeout(openTimeout);
    return _Link(this, dc, out.stream);
  }

  @override
  Future<void> close() async {
    try {
      await _dc?.close();
    } catch (_) {}
    try {
      await _pc?.close();
    } catch (_) {}
    _dc = null;
    _pc = null;
  }
}

class _Link implements DirectLink {
  final FlutterWebRtcDialer _d;
  final RTCDataChannel _dc;
  @override
  final Stream<dynamic> messages;
  _Link(this._d, this._dc, this.messages);
  @override
  void sendText(String s) => _dc.send(RTCDataChannelMessage(s));
  @override
  void sendBinary(Uint8List b) => _dc.send(RTCDataChannelMessage.fromBinary(b));
  @override
  Future<void> close() => _d.close();
}
