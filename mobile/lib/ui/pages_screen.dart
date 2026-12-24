import 'package:flutter/material.dart';
import '../net/connection.dart';
import 'mascot.dart';
import 'theme.dart';

/// Dashboards and documents the agents made, read only. Markdown pages show as text; HTML pages open on the desktop.
class PagesScreen extends StatefulWidget {
  final RemoteConnection conn;
  const PagesScreen({super.key, required this.conn});
  @override
  State<PagesScreen> createState() => _PagesScreenState();
}

class _PagesScreenState extends State<PagesScreen> {
  List<Map<String, dynamic>>? _pages;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final r = await widget.conn.rpc('GET', '/api/pages');
      if (!mounted) return;
      setState(() {
        _pages = r.ok ? (r.body as List).cast<Map<String, dynamic>>() : const [];
        _error = r.ok ? null : 'Pages need a newer KochuKunj on your desktop (${r.status}).';
      });
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Scaffold(
      appBar: AppBar(title: const Text('Pages')),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(padding: const EdgeInsets.all(16), children: [
          if (_error != null) Padding(padding: const EdgeInsets.only(bottom: 12), child: Text(_error!, style: TextStyle(color: t.colorScheme.error))),
          if (_pages == null && _error == null) const Center(child: Padding(padding: EdgeInsets.all(40), child: CircularProgressIndicator())),
          if (_pages != null && _pages!.isEmpty)
            Padding(
              padding: const EdgeInsets.symmetric(vertical: 40),
              child: Column(children: [
                const Mascot(size: 100, mood: Mood.sleepy),
                const SizedBox(height: 14),
                Text('No pages yet. Ask an agent for a dashboard or a report.', textAlign: TextAlign.center, style: t.textTheme.bodyLarge?.copyWith(color: t.colorScheme.onSurfaceVariant)),
              ]),
            ),
          for (final p in _pages ?? const <Map<String, dynamic>>[])
            Card(
              child: ListTile(
                leading: const Icon(Icons.article_rounded, color: Brand.lavender),
                title: Text((p['title'] as String?) ?? 'Page', style: const TextStyle(fontWeight: FontWeight.w700)),
                subtitle: Text('${p['agent'] ?? ''} · ${p['kind'] == 'html' ? 'HTML' : 'Document'}'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () => Navigator.push(context, MaterialPageRoute(builder: (_) => PageScreen(conn: widget.conn, id: p['id'] as String, title: (p['title'] as String?) ?? 'Page'))),
              ),
            ),
        ]),
      ),
    );
  }
}

class PageScreen extends StatefulWidget {
  final RemoteConnection conn;
  final String id, title;
  const PageScreen({super.key, required this.conn, required this.id, required this.title});
  @override
  State<PageScreen> createState() => _PageScreenState();
}

class _PageScreenState extends State<PageScreen> {
  Map<String, dynamic>? _page;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final r = await widget.conn.rpc('GET', '/api/pages/${widget.id}');
      if (!mounted) return;
      setState(() { _page = r.ok ? r.body as Map<String, dynamic> : null; _error = r.ok ? null : 'Could not open this page (${r.status}).'; });
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final p = _page;
    return Scaffold(
      appBar: AppBar(title: Text(widget.title, overflow: TextOverflow.ellipsis)),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(padding: const EdgeInsets.all(16), children: [
          if (_error != null) Text(_error!, style: TextStyle(color: t.colorScheme.error)),
          if (p == null && _error == null) const Center(child: Padding(padding: EdgeInsets.all(40), child: CircularProgressIndicator())),
          if (p != null) ...[
            Text('by ${p['agent'] ?? 'an agent'}', style: t.textTheme.labelMedium?.copyWith(color: t.colorScheme.onSurfaceVariant)),
            const SizedBox(height: 12),
            if (p['kind'] == 'html')
              Text('This page is a full HTML page. Open it on your desktop to see it as it is meant to look.', style: t.textTheme.bodyMedium)
            else
              // Charts and diagrams show as their source here; the desktop draws them.
              SelectableText((p['content'] as String?) ?? '', style: t.textTheme.bodyMedium?.copyWith(height: 1.45)),
          ],
        ]),
      ),
    );
  }
}
