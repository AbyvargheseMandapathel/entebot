import 'dart:math' as math;
import 'package:flutter/material.dart';
import 'theme.dart';

enum Mood { happy, thinking, sleepy, worried }

/// A little round robot that bobs and blinks. Drawn in code, so it costs no assets.
class Mascot extends StatefulWidget {
  final double size;
  final Mood mood;
  final Color color;
  final bool animate;

  /// Where in the loop to start, 0 to 1.
  final double phase;
  const Mascot({super.key, this.size = 64, this.mood = Mood.happy, this.color = Brand.lavender, this.animate = true, this.phase = 0});

  @override
  State<Mascot> createState() => _MascotState();
}

class _MascotState extends State<Mascot> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this, duration: const Duration(milliseconds: 3200));

  @override
  void initState() {
    super.initState();
    _c.value = widget.phase; // each one moves in its own time
  }

  // Runs before the first build and again when the system's "remove animations" setting changes.
  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _sync();
  }

  @override
  void didUpdateWidget(Mascot old) {
    super.didUpdateWidget(old);
    _sync();
  }

  void _sync() {
    final move = widget.animate && !MediaQuery.disableAnimationsOf(context);
    if (move && !_c.isAnimating) _c.repeat();
    if (!move && _c.isAnimating) _c.stop();
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    return RepaintBoundary(
      child: AnimatedBuilder(
        animation: _c,
        builder: (_, _) => CustomPaint(
          size: Size.square(widget.size),
          painter: _MascotPainter(t: _c.value, mood: widget.mood, color: widget.color),
        ),
      ),
    );
  }
}

class _MascotPainter extends CustomPainter {
  final double t;
  final Mood mood;
  final Color color;
  _MascotPainter({required this.t, required this.mood, required this.color});

  @override
  void paint(Canvas canvas, Size size) {
    final s = size.width;
    final bob = math.sin(t * 2 * math.pi) * s * 0.025;
    // Blink near the end of each loop.
    final blink = mood != Mood.sleepy && t > 0.92 && t < 0.97;

    canvas.save();
    canvas.translate(0, bob);
    // Rock gently from the feet.
    canvas.translate(s / 2, s);
    canvas.rotate(math.sin(t * 2 * math.pi + 1) * 0.05);
    canvas.translate(-s / 2, -s);

    final dark = Color.lerp(color, Colors.black, 0.25)!;
    final light = Color.lerp(color, Colors.white, 0.35)!;

    // Antenna
    final stem = Paint()
      ..color = dark
      ..strokeWidth = s * 0.035
      ..strokeCap = StrokeCap.round;
    final sway = math.sin(t * 4 * math.pi) * s * 0.03;
    canvas.drawLine(Offset(s * 0.5, s * 0.2), Offset(s * 0.5 + sway, s * 0.08), stem);
    canvas.drawCircle(Offset(s * 0.5 + sway, s * 0.07), s * 0.055, Paint()..color = mood == Mood.thinking ? Brand.butter : Brand.peach);

    // Body
    final body = RRect.fromRectAndRadius(Rect.fromLTWH(s * 0.1, s * 0.18, s * 0.8, s * 0.72), Radius.circular(s * 0.3));
    canvas.drawRRect(body.shift(Offset(0, s * 0.03)), Paint()..color = dark.withValues(alpha: 0.35));
    canvas.drawRRect(
      body,
      Paint()
        ..shader = LinearGradient(begin: Alignment.topLeft, end: Alignment.bottomRight, colors: [light, color])
            .createShader(body.outerRect),
    );

    // Face plate
    final face = RRect.fromRectAndRadius(Rect.fromLTWH(s * 0.2, s * 0.32, s * 0.6, s * 0.42), Radius.circular(s * 0.2));
    canvas.drawRRect(face, Paint()..color = Colors.white.withValues(alpha: 0.92));

    // Eyes
    final ink = Paint()..color = const Color(0xFF2B2540);
    final look = mood == Mood.thinking ? Offset(s * 0.02, -s * 0.03) : Offset.zero;
    for (final x in [0.37, 0.63]) {
      final c = Offset(s * x, s * 0.5) + look;
      if (blink || mood == Mood.sleepy) {
        final p = Paint()
          ..color = ink.color
          ..strokeWidth = s * 0.03
          ..strokeCap = StrokeCap.round
          ..style = PaintingStyle.stroke;
        canvas.drawArc(Rect.fromCenter(center: c, width: s * 0.1, height: s * 0.06), 0, math.pi, false, p);
      } else {
        canvas.drawOval(Rect.fromCenter(center: c, width: s * 0.09, height: s * 0.11), ink);
        canvas.drawCircle(c + Offset(s * 0.015, -s * 0.02), s * 0.018, Paint()..color = Colors.white);
      }
    }

    // Cheeks
    final blush = Paint()..color = Brand.rose.withValues(alpha: 0.45);
    canvas.drawOval(Rect.fromCenter(center: Offset(s * 0.28, s * 0.6), width: s * 0.09, height: s * 0.05), blush);
    canvas.drawOval(Rect.fromCenter(center: Offset(s * 0.72, s * 0.6), width: s * 0.09, height: s * 0.05), blush);

    // Mouth
    final mouth = Paint()
      ..color = ink.color
      ..style = PaintingStyle.stroke
      ..strokeWidth = s * 0.028
      ..strokeCap = StrokeCap.round;
    final mc = Offset(s * 0.5, s * 0.62);
    switch (mood) {
      case Mood.happy:
        canvas.drawArc(Rect.fromCenter(center: mc, width: s * 0.14, height: s * 0.1), 0.2, math.pi - 0.4, false, mouth);
      case Mood.thinking:
        canvas.drawCircle(mc + Offset(s * 0.02, s * 0.01), s * 0.022, mouth);
      case Mood.sleepy:
        canvas.drawLine(mc + Offset(-s * 0.04, s * 0.01), mc + Offset(s * 0.04, s * 0.01), mouth);
        _zzz(canvas, s);
      case Mood.worried:
        canvas.drawArc(Rect.fromCenter(center: mc + Offset(0, s * 0.04), width: s * 0.12, height: s * 0.08), math.pi + 0.3, math.pi - 0.6, false, mouth);
    }

    // Little arms
    final arm = Paint()..color = dark;
    final wave = mood == Mood.happy ? math.sin(t * 4 * math.pi) * 0.25 : 0.0;
    canvas.save();
    canvas.translate(s * 0.1, s * 0.62);
    canvas.rotate(-0.3 + wave);
    canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(-s * 0.08, -s * 0.04, s * 0.1, s * 0.08), Radius.circular(s * 0.04)), arm);
    canvas.restore();
    canvas.drawRRect(RRect.fromRectAndRadius(Rect.fromLTWH(s * 0.88, s * 0.58, s * 0.08, s * 0.08), Radius.circular(s * 0.04)), arm);

    canvas.restore();
  }

  void _zzz(Canvas canvas, double s) {
    final fade = (math.sin(t * 2 * math.pi) + 1) / 2;
    final tp = TextPainter(
      text: TextSpan(text: 'z', style: TextStyle(fontSize: s * 0.16, fontWeight: FontWeight.w800, color: Brand.lavender.withValues(alpha: 0.4 + fade * 0.6))),
      textDirection: TextDirection.ltr,
    )..layout();
    tp.paint(canvas, Offset(s * 0.8, s * 0.05 - fade * s * 0.05));
  }

  @override
  bool shouldRepaint(_MascotPainter o) => o.t != t || o.mood != mood || o.color != color;
}

/// A soft round badge with a mascot inside, for avatars.
class MascotAvatar extends StatelessWidget {
  final String name;
  final double size;
  final Mood mood;
  const MascotAvatar({super.key, required this.name, this.size = 48, this.mood = Mood.happy});

  @override
  Widget build(BuildContext context) {
    final c = Brand.forName(name);
    return Container(
      width: size,
      height: size,
      decoration: BoxDecoration(color: c.withValues(alpha: 0.16), borderRadius: BorderRadius.circular(size * 0.34)),
      padding: EdgeInsets.all(size * 0.1),
      child: Mascot(size: size * 0.8, color: c, mood: mood, phase: name.codeUnits.fold(0, (a, b) => (a * 31 + b) % 100) / 100),
    );
  }
}

/// Three dots that hop in turn.
class TypingDots extends StatefulWidget {
  final Color color;
  const TypingDots({super.key, required this.color});
  @override
  State<TypingDots> createState() => _TypingDotsState();
}

class _TypingDotsState extends State<TypingDots> with SingleTickerProviderStateMixin {
  late final AnimationController _c = AnimationController(vsync: this, duration: const Duration(milliseconds: 1100))..repeat();
  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
        animation: _c,
        builder: (_, _) => Row(mainAxisSize: MainAxisSize.min, children: [
          for (var i = 0; i < 3; i++)
            Transform.translate(
              offset: Offset(0, -4 * math.max(0, math.sin((_c.value - i * 0.15) * 2 * math.pi))),
              child: Container(
                margin: const EdgeInsets.symmetric(horizontal: 2.5),
                width: 7,
                height: 7,
                decoration: BoxDecoration(color: widget.color, shape: BoxShape.circle),
              ),
            ),
        ]),
      );
}

/// A group chat: up to three of its agents' mascots, overlapped.
class GroupAvatar extends StatelessWidget {
  final List<String> names;
  final double size;
  const GroupAvatar({super.key, required this.names, this.size = 48});

  @override
  Widget build(BuildContext context) {
    final shown = names.take(3).toList();
    final small = size * 0.62;
    return SizedBox(
      width: size,
      height: size,
      child: Stack(children: [
        for (var i = 0; i < shown.length; i++)
          Positioned(
            left: shown.length == 1 ? (size - small) / 2 : i * ((size - small) / (shown.length - 1)),
            top: i.isOdd ? size - small : 0,
            child: MascotAvatar(name: shown[i], size: small),
          ),
      ]),
    );
  }
}
