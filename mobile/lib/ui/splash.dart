import 'dart:math' as math;

import 'package:flutter/material.dart';

import 'mascot.dart';
import 'theme.dart';

/// The first screen. It starts exactly like the Android launch screen (the logo, 144 px, centred on the
/// brand background), so the hand-over is invisible, then comes alive: the logo floats on a soft glow,
/// the name and a line fade in, and three dots wait while the app gets ready.
class Splash extends StatefulWidget {
  const Splash({super.key});
  @override
  State<Splash> createState() => _SplashState();
}

class _SplashState extends State<Splash> with TickerProviderStateMixin {
  late final AnimationController _in = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 900),
  )..forward();
  late final AnimationController _loop = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 2400),
  )..repeat();

  @override
  void dispose() {
    _in.dispose();
    _loop.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final dark = Theme.of(context).brightness == Brightness.dark;
    final bg = dark
        ? const Color(0xFF15131F)
        : const Color(0xFFFBF9FF); // = splash_bg in the Android resources
    final ink = dark ? Colors.white : const Color(0xFF1C1830);
    final reveal = CurvedAnimation(
      parent: _in,
      curve: const Interval(0.35, 1, curve: Curves.easeOutCubic),
    );
    return Scaffold(
      backgroundColor: bg,
      body: SizedBox.expand(
        child: AnimatedBuilder(
          animation: Listenable.merge([_in, _loop]),
          builder: (_, _) {
            final t = _loop.value * 2 * math.pi;
            // The logo is pinned to the exact centre, where the launch screen drew it; the text sits below.
            return Stack(
              alignment: Alignment.center,
              children: [
                SizedBox(
                  width: 260,
                  height: 220,
                  child: Stack(
                    alignment: Alignment.center,
                    children: [
                      Opacity(
                        opacity: 0.55 + 0.25 * math.sin(t),
                        child: Container(
                          width: 230 + 14 * math.sin(t),
                          height: 230 + 14 * math.sin(t),
                          decoration: BoxDecoration(
                            shape: BoxShape.circle,
                            gradient: RadialGradient(
                              colors: [
                                Brand.lavender.withValues(
                                  alpha: dark ? 0.45 : 0.28,
                                ),
                                Brand.lavender.withValues(alpha: 0),
                              ],
                            ),
                          ),
                        ),
                      ),
                      Transform.translate(
                        offset: Offset(0, -6 * math.sin(t) * reveal.value),
                        child: Image.asset(
                          'assets/logo.png',
                          width: 144,
                          height: 144,
                          filterQuality: FilterQuality.medium,
                        ),
                      ),
                    ],
                  ),
                ),
                Transform.translate(
                  offset: const Offset(0, 160),
                  child: FadeTransition(
                    opacity: reveal,
                    child: SlideTransition(
                      position: Tween(
                        begin: const Offset(0, 0.4),
                        end: Offset.zero,
                      ).animate(reveal),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            'KochuKunj',
                            style: TextStyle(
                              fontSize: 32,
                              fontWeight: FontWeight.w800,
                              letterSpacing: -0.6,
                              color: ink,
                            ),
                          ),
                          const SizedBox(height: 4),
                          Text(
                            'Your agents, in your pocket',
                            style: TextStyle(
                              fontSize: 14,
                              color: ink.withValues(alpha: 0.55),
                            ),
                          ),
                          const SizedBox(height: 22),
                          const TypingDots(color: Brand.lavender),
                        ],
                      ),
                    ),
                  ),
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}
