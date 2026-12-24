import 'package:flutter/material.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:local_auth/local_auth.dart';
import 'mascot.dart';

/// App lock settings: on or off, and how long the app may be away before it locks again.
class LockSettings {
  static const _storage = FlutterSecureStorage();
  static const _kOn = 'lock_on', _kAfter = 'lock_after';

  /// Seconds away before re-locking.
  static const choices = <int, String>{0: 'Immediately', 60: 'After 1 minute', 300: 'After 5 minutes', 900: 'After 15 minutes', 3600: 'After 1 hour'};

  static final ValueNotifier<bool> enabled = ValueNotifier(false);
  static final ValueNotifier<int> after = ValueNotifier(0);

  static Future<void> load() async {
    enabled.value = await _storage.read(key: _kOn) == '1';
    after.value = int.tryParse(await _storage.read(key: _kAfter) ?? '') ?? 0;
  }

  static Future<void> setEnabled(bool v) async { enabled.value = v; await _storage.write(key: _kOn, value: v ? '1' : '0'); }
  static Future<void> setAfter(int v) async { after.value = v; await _storage.write(key: _kAfter, value: '$v'); }

  /// Fingerprint, face or the phone's own PIN, pattern or password.
  static Future<bool> authenticate(String reason) async {
    final auth = LocalAuthentication();
    try {
      if (!await auth.isDeviceSupported()) return false;
      return await auth.authenticate(localizedReason: reason);
    } catch (_) {
      return false;
    }
  }
}

/// Covers [child] with a lock screen while the app is locked. Locks on start and after the app has been
/// away longer than the chosen time.
class AppLock extends StatefulWidget {
  final Widget child;
  const AppLock({super.key, required this.child});
  @override
  State<AppLock> createState() => _AppLockState();
}

class _AppLockState extends State<AppLock> with WidgetsBindingObserver {
  bool _locked = true, _ready = false, _busy = false;
  DateTime? _leftAt;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    LockSettings.load().then((_) {
      if (!mounted) return;
      setState(() { _ready = true; _locked = LockSettings.enabled.value; });
      if (_locked) _unlock();
    });
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (!LockSettings.enabled.value || _busy) return; // the fingerprint prompt itself pauses the app
    if (state == AppLifecycleState.paused || state == AppLifecycleState.hidden) {
      _leftAt ??= DateTime.now();
    } else if (state == AppLifecycleState.resumed && _leftAt != null) {
      final away = DateTime.now().difference(_leftAt!).inSeconds;
      _leftAt = null;
      if (away >= LockSettings.after.value && !_locked) {
        setState(() => _locked = true);
        _unlock();
      }
    }
  }

  Future<void> _unlock() async {
    if (_busy) return;
    _busy = true;
    final ok = await LockSettings.authenticate('Unlock KochuKunj');
    // Let the lifecycle events from the prompt settle before watching again.
    await Future<void>.delayed(const Duration(milliseconds: 600));
    _busy = false;
    _leftAt = null;
    if (ok && mounted) setState(() => _locked = false);
  }

  @override
  Widget build(BuildContext context) {
    if (!_ready || !_locked) return widget.child;
    final t = Theme.of(context);
    return Scaffold(
      body: Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            const Mascot(size: 96, mood: Mood.sleepy),
            const SizedBox(height: 20),
            Text('KochuKunj is locked', style: t.textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700)),
            const SizedBox(height: 8),
            Text('Use your fingerprint, face or phone PIN to open it.', textAlign: TextAlign.center, style: t.textTheme.bodyMedium?.copyWith(color: t.colorScheme.onSurfaceVariant)),
            const SizedBox(height: 24),
            FilledButton.icon(onPressed: _unlock, icon: const Icon(Icons.lock_open_rounded), label: const Text('Unlock')),
          ]),
        ),
      ),
    );
  }
}

/// Turn the lock on or off and choose when it locks again.
class LockSettingsScreen extends StatelessWidget {
  const LockSettingsScreen({super.key});

  Future<void> _toggle(BuildContext context, bool v) async {
    // Prove it works (and that it is you) before changing it either way.
    if (!await LockSettings.authenticate(v ? 'Turn on app lock' : 'Turn off app lock')) {
      if (context.mounted) {
        ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Could not verify. Set up a screen lock or fingerprint in your phone settings first.')));
      }
      return;
    }
    await LockSettings.setEnabled(v);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('App lock')),
      body: ValueListenableBuilder<bool>(
        valueListenable: LockSettings.enabled,
        builder: (context, on, _) => ListView(children: [
          SwitchListTile(
            title: const Text('Lock KochuKunj'),
            subtitle: const Text('Ask for your fingerprint, face or phone PIN before the app opens'),
            value: on,
            onChanged: (v) => _toggle(context, v),
          ),
          if (on) ...[
            const Padding(padding: EdgeInsets.fromLTRB(16, 16, 16, 4), child: Text('Lock again')),
            ValueListenableBuilder<int>(
              valueListenable: LockSettings.after,
              builder: (context, a, _) => RadioGroup<int>(
                groupValue: a,
                onChanged: (v) { if (v != null) LockSettings.setAfter(v); },
                child: Column(children: [
                  for (final e in LockSettings.choices.entries) RadioListTile<int>(value: e.key, title: Text(e.value)),
                ]),
              ),
            ),
          ],
          const Padding(
            padding: EdgeInsets.all(16),
            child: Text('Chats are always hidden in the recent-apps screen and from screenshots.'),
          ),
        ]),
      ),
    );
  }
}
