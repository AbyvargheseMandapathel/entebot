import 'dart:math';

/// Waits between reconnect attempts: short at first, doubling up to a ceiling. A little random spread keeps
/// many phones from retrying in the same instant after an outage.
class Backoff {
  final Duration min, max;
  final double jitter;
  final Random _rng;
  late Duration _next;

  Backoff({this.min = const Duration(seconds: 1), this.max = const Duration(seconds: 30), this.jitter = 0.2, Random? random}) : _rng = random ?? Random() {
    _next = min;
  }

  Duration next() {
    final base = _next;
    _next = Duration(milliseconds: (_next.inMilliseconds * 2).clamp(min.inMilliseconds, max.inMilliseconds));
    return Duration(milliseconds: (base.inMilliseconds * (1 + _rng.nextDouble() * jitter)).round());
  }

  void reset() => _next = min;
}
