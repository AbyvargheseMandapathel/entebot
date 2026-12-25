import 'package:flutter/material.dart';
import '../net/connection.dart';
import '../net/direct.dart';
import '../net/credentials.dart';
import '../net/push.dart';
import 'agents_screen.dart';
import 'pair_screen.dart';
import 'lock.dart';
import 'splash.dart';
import 'theme.dart';

class KochuKunjApp extends StatelessWidget {
  const KochuKunjApp({super.key});

  @override
  Widget build(BuildContext context) {
    return MaterialApp(
      title: 'KochuKunj',
      debugShowCheckedModeBanner: false,
      theme: buildTheme(Brightness.light),
      darkTheme: buildTheme(Brightness.dark),
      home: const AppLock(child: Root()),
    );
  }
}

/// Paired or not decides the screen. The connection lives as long as the pairing does.
class Root extends StatefulWidget {
  const Root({super.key});
  @override
  State<Root> createState() => _RootState();
}

class _RootState extends State<Root> with WidgetsBindingObserver {
  final _store = CredentialStore();
  Credentials? _cred;
  RemoteConnection? _conn;
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    // Keep the splash up for a moment even when loading is instant, so it never just flickers.
    Future.wait([_store.load(), Future<void>.delayed(const Duration(milliseconds: 1400))]).then((r) {
      final c = r[0] as Credentials?;
      if (!mounted) return;
      setState(() {
        _loading = false;
        if (c != null) _attach(c);
      });
    });
  }

  void _attach(Credentials c) {
    _cred = c;
    _conn = RemoteConnection(c, directDialer: FlutterWebRtcDialer.new)..start();
    _conn!.addListener(_watch);
    Push.register(c); // in the background; push stays off when this build has no Firebase set-up
  }

  // The desktop removed this phone: forget everything and go back to pairing.
  void _watch() {
    if (_conn?.state == LinkState.unpaired) _unpair();
  }

  Future<void> _paired(Credentials c) async {
    await _store.save(c);
    setState(() => _attach(c));
  }

  Future<void> _unpair() async {
    final conn = _conn, cred = _cred;
    _conn = null;
    if (cred != null) await Push.unregister(cred);
    _cred = null;
    await conn?.close();
    await _store.clear();
    if (mounted) setState(() {});
  }

  // Back in the foreground: the link may have died while the phone slept, so check it. In the background: let it go.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) _conn?.onResumed();
    if (state == AppLifecycleState.paused) _conn?.onPaused();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _conn?.close();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final Widget screen = _loading
        ? const Splash(key: ValueKey('splash'))
        : (_cred == null || _conn == null)
            ? PairScreen(key: const ValueKey('pair'), onPaired: _paired)
            : AgentsScreen(key: const ValueKey('agents'), conn: _conn!, onUnpair: _unpair);
    return AnimatedSwitcher(duration: const Duration(milliseconds: 450), switchInCurve: Curves.easeOut, child: screen);
  }
}
