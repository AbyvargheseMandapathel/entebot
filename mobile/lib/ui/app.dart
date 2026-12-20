import 'package:flutter/material.dart';
import '../net/connection.dart';
import '../net/direct.dart';
import '../net/credentials.dart';
import 'agents_screen.dart';
import 'pair_screen.dart';

class EnteApp extends StatelessWidget {
  const EnteApp({super.key});

  @override
  Widget build(BuildContext context) {
    const seed = Color(0xFF6D5EF5);
    return MaterialApp(
      title: 'Ente',
      debugShowCheckedModeBanner: false,
      theme: ThemeData(colorSchemeSeed: seed, useMaterial3: true),
      darkTheme: ThemeData(colorSchemeSeed: seed, brightness: Brightness.dark, useMaterial3: true),
      home: const Root(),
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
    _store.load().then((c) {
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
    final conn = _conn;
    _conn = null;
    _cred = null;
    await conn?.close();
    await _store.clear();
    if (mounted) setState(() {});
  }

  // Back in the foreground: the link may have died while the phone slept, so check it.
  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) _conn?.onResumed();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _conn?.close();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    if (_loading) return const Scaffold(body: Center(child: CircularProgressIndicator()));
    if (_cred == null || _conn == null) return PairScreen(onPaired: _paired);
    return AgentsScreen(conn: _conn!, onUnpair: _unpair);
  }
}
