import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:mobile_scanner/mobile_scanner.dart';
import '../net/credentials.dart';
import '../net/pairing.dart';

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
      appBar: AppBar(title: const Text('Pair with your desktop')),
      body: SafeArea(
        child: ListView(padding: const EdgeInsets.all(16), children: [
          Text('On your computer, open Ente, then Menu → Pair phone, and scan the code.', style: t.textTheme.bodyLarge),
          const SizedBox(height: 16),
          if (_scan)
            ClipRRect(
              borderRadius: BorderRadius.circular(16),
              child: SizedBox(
                height: 320,
                child: MobileScanner(
                  onDetect: (cap) {
                    final v = cap.barcodes.map((b) => b.rawValue).whereType<String>().where((s) => s.startsWith('ente://')).firstOrNull;
                    if (v != null && !_busy) { setState(() => _scan = false); _go(v); }
                  },
                  errorBuilder: (c, e) => Center(child: Padding(padding: const EdgeInsets.all(16), child: Text('Camera unavailable. Paste the link below instead.', style: t.textTheme.bodyMedium))),
                ),
              ),
            ),
          if (_busy) const Padding(padding: EdgeInsets.all(24), child: Center(child: CircularProgressIndicator())),
          if (_error != null) Padding(padding: const EdgeInsets.only(top: 12), child: Text(_error!, style: TextStyle(color: t.colorScheme.error))),
          const SizedBox(height: 24),
          Text('Or paste the pairing link', style: t.textTheme.labelLarge),
          const SizedBox(height: 8),
          TextField(controller: _text, decoration: const InputDecoration(border: OutlineInputBorder(), hintText: 'ente://pair?…'), minLines: 1, maxLines: 3),
          const SizedBox(height: 8),
          FilledButton(onPressed: _busy ? null : () => _go(_text.text), child: const Text('Pair')),
        ]),
      ),
    );
  }
}
