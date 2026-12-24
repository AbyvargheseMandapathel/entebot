import 'package:flutter/material.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import '../net/credentials.dart';
import '../net/pairing.dart';
import 'mascot.dart';
import 'theme.dart';

class PairScreen extends StatefulWidget {
  final Future<void> Function(Credentials) onPaired;
  const PairScreen({super.key, required this.onPaired});
  @override
  State<PairScreen> createState() => _PairScreenState();
}

class _PairScreenState extends State<PairScreen> {
  final _text = TextEditingController();
  bool _busy = false, _scan = true;
  String? _error;

  Future<void> _go(String raw) async {
    if (_busy) return;
    setState(() { _busy = true; _error = null; });
    try {
      final creds = await pair(PairingLink.parse(raw.trim()), 'Android phone');
      await widget.onPaired(creds);
    } on PairingException catch (e) {
      if (mounted) setState(() { _error = e.message; _busy = false; _scan = true; });
    } catch (_) {
      if (mounted) setState(() { _error = 'Could not reach the server. Check your connection and try again.'; _busy = false; _scan = true; });
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Scaffold(
      body: SafeArea(
        child: ListView(padding: const EdgeInsets.fromLTRB(20, 24, 20, 24), children: [
          Center(child: Mascot(size: 120, mood: _busy ? Mood.thinking : _error != null ? Mood.worried : Mood.happy)),
          const SizedBox(height: 16),
          Text("Hi, I'm KochuKunj!", textAlign: TextAlign.center, style: t.textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w800)),
          const SizedBox(height: 8),
          Text("Let's connect to your desktop.\nOpen KochuKunj there, then Menu → Pair phone, and scan the code.",
              textAlign: TextAlign.center, style: t.textTheme.bodyLarge?.copyWith(color: t.colorScheme.onSurfaceVariant)),
          const SizedBox(height: 24),
          if (_scan)
            Container(
              padding: const EdgeInsets.all(4),
              decoration: BoxDecoration(gradient: Brand.gradient, borderRadius: BorderRadius.circular(28)),
              child: ClipRRect(
                borderRadius: BorderRadius.circular(24),
                child: SizedBox(
                  height: 300,
                  child: MobileScanner(
                    onDetect: (cap) {
                      final v = cap.barcodes.map((b) => b.rawValue).whereType<String>().where((s) => s.startsWith('kochukunj://')).firstOrNull;
                      if (v != null && !_busy) { setState(() => _scan = false); _go(v); }
                    },
                    errorBuilder: (c, e) => Container(
                      color: t.colorScheme.surfaceContainerHighest,
                      alignment: Alignment.center,
                      padding: const EdgeInsets.all(16),
                      child: Text('Camera unavailable. Paste the link below instead.', textAlign: TextAlign.center, style: t.textTheme.bodyMedium),
                    ),
                  ),
                ),
              ),
            ),
          if (_busy) Padding(padding: const EdgeInsets.all(24), child: Center(child: Text('Saying hello to your desktop…', style: t.textTheme.bodyMedium))),
          if (_error != null)
            Container(
              margin: const EdgeInsets.only(top: 16),
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(color: t.colorScheme.errorContainer, borderRadius: BorderRadius.circular(16)),
              child: Text(_error!, style: TextStyle(color: t.colorScheme.onErrorContainer)),
            ),
          const SizedBox(height: 28),
          Row(children: [
            const Expanded(child: Divider()),
            Padding(padding: const EdgeInsets.symmetric(horizontal: 12), child: Text('or paste the link', style: t.textTheme.labelMedium?.copyWith(color: t.colorScheme.outline))),
            const Expanded(child: Divider()),
          ]),
          const SizedBox(height: 14),
          TextField(controller: _text, decoration: const InputDecoration(hintText: 'kochukunj://pair?…', prefixIcon: Icon(Icons.link_rounded)), minLines: 1, maxLines: 3),
          const SizedBox(height: 12),
          FilledButton(onPressed: _busy ? null : () => _go(_text.text), child: const Text('Pair')),
        ]),
      ),
    );
  }
}
