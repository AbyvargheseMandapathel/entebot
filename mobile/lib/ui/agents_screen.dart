import 'dart:async';
import 'package:flutter/material.dart';
import '../net/connection.dart';
import 'chat_screen.dart';

class AgentsScreen extends StatefulWidget {
  final RemoteConnection conn;
  final Future<void> Function() onUnpair;
  const AgentsScreen({super.key, required this.conn, required this.onUnpair});
  @override
  State<AgentsScreen> createState() => _AgentsScreenState();
}

class _AgentsScreenState extends State<AgentsScreen> {
  List<dynamic> _agents = [];
  bool _stopped = false;
  String? _error;
  StreamSubscription<Map<String, dynamic>>? _sub;
  LinkState? _seen;

  @override
  void initState() {
    super.initState();
    widget.conn.addListener(_onLink);
    _sub = widget.conn.events.listen((e) {
      if (e['type'] == 'message') _load();
    });
    _onLink();
  }

  void _onLink() {
    if (!mounted) return;
    final s = widget.conn.state;
    if (s == LinkState.online && _seen != LinkState.online) _load();
    _seen = s;
    setState(() {});
  }

  Future<void> _load() async {
    try {
      final r = await widget.conn.rpc('GET', '/api/agents');
      final e = await widget.conn.rpc('GET', '/api/emergency');
      if (!mounted) return;
      setState(() {
        _agents = r.ok ? (r.body as List) : _agents;
        _stopped = e.ok && e.body['stopped'] == true;
        _error = r.ok ? null : 'Could not load agents (${r.status}).';
      });
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _stopAll() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        title: const Text('Stop everything?'),
        content: const Text('Every agent stops and new tool calls are refused until you resume.'),
        actions: [TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Cancel')), FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Stop all'))],
      ),
    );
    if (ok == true) { await _call('/api/emergency/stop'); _load(); }
  }

  Future<void> _call(String path) async {
    try {
      final r = await widget.conn.rpc('POST', path, {});
      if (!r.ok && mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed (${r.status})')));
    } on RemoteException catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  @override
  void dispose() {
    widget.conn.removeListener(_onLink);
    _sub?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final s = widget.conn.state;
    final online = s == LinkState.online;
    return Scaffold(
      appBar: AppBar(
        title: Row(mainAxisSize: MainAxisSize.min, children: [
          const Text('Ente'),
          if (widget.conn.pathLabel != null) ...[
            const SizedBox(width: 10),
            Tooltip(
              message: switch (widget.conn.pathLabel) {
                'Direct' => 'Connected straight to your computer',
                'Relay' => 'Connected through the encrypted relay',
                _ => 'Connected through the server (encrypted end to end)',
              },
              child: Chip(
                visualDensity: VisualDensity.compact,
                avatar: Icon(widget.conn.pathLabel == 'Direct' ? Icons.bolt : Icons.swap_horiz, size: 16),
                label: Text(widget.conn.pathLabel!, style: t.textTheme.labelSmall),
              ),
            ),
          ],
        ]),
        actions: [
          IconButton(tooltip: 'Stop all agents', icon: const Icon(Icons.stop_circle_outlined), onPressed: online ? _stopAll : null),
          PopupMenuButton<String>(
            onSelected: (v) async {
              if (v == 'resume') { await _call('/api/emergency/resume'); _load(); }
              if (v == 'unpair') widget.onUnpair();
            },
            itemBuilder: (c) => [
              if (_stopped) const PopupMenuItem(value: 'resume', child: Text('Resume agents')),
              const PopupMenuItem(value: 'unpair', child: Text('Unpair this phone')),
            ],
          ),
        ],
      ),
      body: Column(children: [
        if (!online)
          MaterialBanner(
            content: Text(s == LinkState.connecting ? 'Connecting to your desktop…' : (widget.conn.lastError ?? 'Offline')),
            leading: s == LinkState.connecting ? const SizedBox(width: 20, height: 20, child: CircularProgressIndicator(strokeWidth: 2)) : const Icon(Icons.cloud_off),
            actions: [if (s != LinkState.connecting) TextButton(onPressed: widget.conn.reconnectNow, child: const Text('Retry now'))],
          ),
        if (_stopped)
          MaterialBanner(content: const Text('All agents are stopped.'), leading: const Icon(Icons.pan_tool), actions: [TextButton(onPressed: () async { await _call('/api/emergency/resume'); _load(); }, child: const Text('Resume'))]),
        Expanded(
          child: RefreshIndicator(
            onRefresh: _load,
            child: _agents.isEmpty
                ? ListView(children: [Padding(padding: const EdgeInsets.all(32), child: Center(child: Text(_error ?? (online ? 'No agents yet. Create one on your desktop.' : ''), style: t.textTheme.bodyMedium)))])
                : ListView.separated(
                    itemCount: _agents.length,
                    separatorBuilder: (_, _) => const Divider(height: 1),
                    itemBuilder: (c, i) {
                      final a = _agents[i] as Map<String, dynamic>;
                      final name = (a['name'] as String?) ?? '?';
                      final last = (a['last_text'] as String?) ?? '';
                      return ListTile(
                        leading: CircleAvatar(backgroundColor: t.colorScheme.primaryContainer, child: Text(name.isEmpty ? '?' : name[0].toUpperCase())),
                        title: Text(name),
                        subtitle: Text(last, maxLines: 1, overflow: TextOverflow.ellipsis),
                        onTap: () => Navigator.push(context, MaterialPageRoute(builder: (_) => ChatScreen(conn: widget.conn, agentId: a['id'] as String, name: name))),
                      );
                    },
                  ),
          ),
        ),
      ]),
    );
  }
}
