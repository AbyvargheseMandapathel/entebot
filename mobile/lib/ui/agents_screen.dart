import 'dart:async';
import 'package:flutter/material.dart';
import '../net/connection.dart';
import 'chat_screen.dart';
import 'lock.dart';
import 'mascot.dart';
import 'pages_screen.dart';
import 'rules_screen.dart';
import 'theme.dart';

class AgentsScreen extends StatefulWidget {
  final RemoteConnection conn;
  final Future<void> Function() onUnpair;
  const AgentsScreen({super.key, required this.conn, required this.onUnpair});
  @override
  State<AgentsScreen> createState() => _AgentsScreenState();
}

class _AgentsScreenState extends State<AgentsScreen> {
  List<dynamic> _agents = [];
  List<dynamic> _groups = const [];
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
      // A desktop without group chats answers 404 or 403: then there are none.
      final g = await widget.conn.rpc('GET', '/api/teams');
      if (!mounted) return;
      setState(() {
        _agents = r.ok ? (r.body as List) : _agents;
        _groups = g.ok ? (g.body as List) : const [];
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
        icon: const Mascot(size: 64, mood: Mood.worried, color: Brand.peach),
        title: const Text('Stop everything?'),
        content: const Text('Every agent stops and new tool calls are refused until you resume.', textAlign: TextAlign.center),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Cancel')),
          FilledButton(
            style: FilledButton.styleFrom(backgroundColor: Theme.of(c).colorScheme.error, foregroundColor: Theme.of(c).colorScheme.onError),
            onPressed: () => Navigator.pop(c, true),
            child: const Text('Stop all'),
          ),
        ],
      ),
    );
    if (ok == true) {
      await _call('/api/emergency/stop');
      _load();
    }
  }

  Future<void> _resume() async {
    await _call('/api/emergency/resume');
    _load();
  }

  Future<void> _confirmUnpair() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (c) => AlertDialog(
        icon: const Mascot(size: 64, mood: Mood.sleepy),
        title: const Text('Unpair this phone?'),
        content: const Text('You will need to scan a new code on your desktop to connect again.', textAlign: TextAlign.center),
        actions: [
          TextButton(onPressed: () => Navigator.pop(c, false), child: const Text('Cancel')),
          FilledButton(onPressed: () => Navigator.pop(c, true), child: const Text('Unpair')),
        ],
      ),
    );
    if (ok == true) widget.onUnpair();
  }

  Future<void> _call(String path) async {
    try {
      final r = await widget.conn.rpc('POST', path, {});
      if (!r.ok && mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('Failed (${r.status})')));
    } on RemoteException catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(e.message)));
    }
  }

  /// Agent names by id, so a group chat can show who wrote each message.
  Map<String, String> get _names => {for (final a in _agents.cast<Map<String, dynamic>>()) a['id'] as String: (a['name'] as String?) ?? '?'};

  void _open(Map<String, dynamic> a) {
    final name = (a['name'] as String?) ?? '?';
    final members = (a['members'] as List?)?.cast<String>();
    Navigator.push(context, MaterialPageRoute(builder: (_) => ChatScreen(conn: widget.conn, agentId: a['id'] as String, name: name, names: _names, members: members)));
  }

  void _openPages() => Navigator.push(context, MaterialPageRoute(builder: (_) => PagesScreen(conn: widget.conn)));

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
      drawer: _Sidebar(
        conn: widget.conn,
        agents: _agents.cast<Map<String, dynamic>>(),
        stopped: _stopped,
        onOpen: (a) {
          Navigator.pop(context);
          _open(a);
        },
        onRefresh: () {
          Navigator.pop(context);
          _load();
        },
        onStopAll: online
            ? () {
                Navigator.pop(context);
                _stopAll();
              }
            : null,
        onResume: () {
          Navigator.pop(context);
          _resume();
        },
        onUnpair: () {
          Navigator.pop(context);
          _confirmUnpair();
        },
      ),
      appBar: AppBar(
        title: const Text('KochuKunj'),
        actions: [
          Padding(padding: const EdgeInsets.only(right: 4), child: StatusPill(conn: widget.conn)),
          IconButton(tooltip: 'Pages', icon: const Icon(Icons.article_rounded), onPressed: online ? _openPages : null),
          IconButton(tooltip: 'Stop all agents', icon: const Icon(Icons.stop_circle_rounded), color: t.colorScheme.error, onPressed: online ? _stopAll : null),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
          children: [
            _Hero(count: _agents.length, online: online),
            const SizedBox(height: 16),
            if (!online)
              _Notice(
                mood: s == LinkState.connecting ? Mood.thinking : Mood.worried,
                color: Brand.sky,
                text: s == LinkState.connecting ? 'Connecting to your desktop…' : (widget.conn.lastError ?? 'Offline'),
                action: s == LinkState.connecting ? null : TextButton(onPressed: widget.conn.reconnectNow, child: const Text('Retry')),
              ),
            if (_stopped)
              _Notice(mood: Mood.sleepy, color: Brand.peach, text: 'All agents are stopped.', action: TextButton(onPressed: _resume, child: const Text('Resume'))),
            if (_agents.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(4, 8, 4, 10),
                child: Text('Your agents', style: t.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w700, color: t.colorScheme.onSurfaceVariant)),
              ),
            if (_agents.isEmpty)
              _Empty(text: _error ?? (online ? 'No agents yet.\nCreate one on your desktop and it will pop up here.' : 'Waiting for your desktop…'))
            else
              for (final a in _agents.cast<Map<String, dynamic>>())
                Padding(padding: const EdgeInsets.only(bottom: 10), child: _AgentCard(agent: a, onTap: () => _open(a))),
            if (_groups.isNotEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(4, 8, 4, 10),
                child: Text('Group chats', style: t.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w700, color: t.colorScheme.onSurfaceVariant)),
              ),
            for (final g in _groups.cast<Map<String, dynamic>>())
              Padding(padding: const EdgeInsets.only(bottom: 10), child: _AgentCard(agent: g, names: _names, onTap: () => _open(g))),
          ],
        ),
      ),
    );
  }
}

class _Hero extends StatelessWidget {
  final int count;
  final bool online;
  const _Hero({required this.count, required this.online});

  @override
  Widget build(BuildContext context) {
    final hour = DateTime.now().hour;
    final hi = hour < 12 ? 'Good morning' : hour < 18 ? 'Good afternoon' : 'Good evening';
    return Container(
      padding: const EdgeInsets.fromLTRB(20, 20, 12, 20),
      decoration: BoxDecoration(
        gradient: Brand.gradient,
        borderRadius: BorderRadius.circular(28),
        boxShadow: [BoxShadow(color: Brand.lavender.withValues(alpha: 0.3), blurRadius: 24, offset: const Offset(0, 10))],
      ),
      child: Row(children: [
        Expanded(
          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
            Text('$hi!', style: const TextStyle(color: Colors.white, fontSize: 24, fontWeight: FontWeight.w800, letterSpacing: -0.4)),
            const SizedBox(height: 6),
            Text(
              online
                  ? (count == 0 ? 'Your crew is ready when you are.' : '$count agent${count == 1 ? '' : 's'} standing by.')
                  : 'Looking for your desktop…',
              style: TextStyle(color: Colors.white.withValues(alpha: 0.9), fontSize: 14.5),
            ),
          ]),
        ),
        Mascot(size: 88, color: Colors.white, mood: online ? Mood.happy : Mood.thinking),
      ]),
    );
  }
}

class _AgentCard extends StatelessWidget {
  final Map<String, dynamic> agent;
  final VoidCallback onTap;
  /// Set for a group chat: names of the agents in it.
  final Map<String, String>? names;
  const _AgentCard({required this.agent, required this.onTap, this.names});

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final name = (agent['name'] as String?) ?? '?';
    final last = (agent['last_text'] as String?) ?? '';
    final members = (agent['members'] as List?)?.cast<String>();
    final who = members?.map((id) => names?[id] ?? '?').join(', ');
    return Card(
      clipBehavior: Clip.antiAlias,
      child: InkWell(
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Row(children: [
            members == null ? MascotAvatar(name: name, size: 52) : GroupAvatar(names: members.map((id) => names?[id] ?? '?').toList(), size: 52),
            const SizedBox(width: 14),
            Expanded(
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text(name, style: t.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700)),
                const SizedBox(height: 3),
                if (who != null) Text(who, maxLines: 1, overflow: TextOverflow.ellipsis, style: t.textTheme.labelSmall?.copyWith(color: Brand.lavender, fontWeight: FontWeight.w700)),
                Text(last.isEmpty ? (who != null ? 'Ask the group for something' : 'Say hi 👋') : last, maxLines: 2, overflow: TextOverflow.ellipsis, style: t.textTheme.bodyMedium?.copyWith(color: t.colorScheme.onSurfaceVariant)),
              ]),
            ),
            Icon(Icons.chevron_right_rounded, color: t.colorScheme.outline),
          ]),
        ),
      ),
    );
  }
}

class _Notice extends StatelessWidget {
  final Mood mood;
  final Color color;
  final String text;
  final Widget? action;
  const _Notice({required this.mood, required this.color, required this.text, this.action});

  @override
  Widget build(BuildContext context) => Container(
        margin: const EdgeInsets.only(bottom: 12),
        padding: const EdgeInsets.fromLTRB(12, 8, 8, 8),
        decoration: BoxDecoration(color: color.withValues(alpha: 0.16), borderRadius: BorderRadius.circular(20)),
        child: Row(children: [
          Mascot(size: 40, mood: mood, color: color),
          const SizedBox(width: 12),
          Expanded(child: Text(text, style: const TextStyle(fontWeight: FontWeight.w600))),
          ?action,
        ]),
      );
}

class _Empty extends StatelessWidget {
  final String text;
  const _Empty({required this.text});
  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.symmetric(vertical: 40),
        child: Column(children: [
          const Mascot(size: 120, mood: Mood.sleepy),
          const SizedBox(height: 16),
          Text(text, textAlign: TextAlign.center, style: Theme.of(context).textTheme.bodyLarge?.copyWith(color: Theme.of(context).colorScheme.onSurfaceVariant)),
        ]),
      );
}

/// Connection path at a glance: Direct, Relay or Server.
class StatusPill extends StatelessWidget {
  final RemoteConnection conn;
  const StatusPill({super.key, required this.conn});

  @override
  Widget build(BuildContext context) {
    final s = conn.state;
    final label = conn.pathLabel ?? (s == LinkState.connecting ? 'Connecting' : 'Offline');
    final color = switch (conn.pathLabel) {
      'Direct' => Brand.mint,
      'Relay' || 'Server' => Brand.sky,
      _ => s == LinkState.connecting ? Brand.butter : Theme.of(context).colorScheme.outline,
    };
    final tip = switch (conn.pathLabel) {
      'Direct' => 'Connected straight to your computer',
      'Relay' => 'Connected through the encrypted relay',
      'Server' => 'Connected through the server (encrypted end to end)',
      _ => label,
    };
    return Tooltip(
      message: tip,
      child: Container(
        padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
        decoration: BoxDecoration(color: color.withValues(alpha: 0.18), borderRadius: BorderRadius.circular(99)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          Container(width: 8, height: 8, decoration: BoxDecoration(color: color, shape: BoxShape.circle)),
          const SizedBox(width: 6),
          Text(label, style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w700)),
        ]),
      ),
    );
  }
}

class _Sidebar extends StatelessWidget {
  final RemoteConnection conn;
  final List<Map<String, dynamic>> agents;
  final bool stopped;
  final void Function(Map<String, dynamic>) onOpen;
  final VoidCallback onRefresh, onResume, onUnpair;
  final VoidCallback? onStopAll;
  const _Sidebar({
    required this.conn,
    required this.agents,
    required this.stopped,
    required this.onOpen,
    required this.onRefresh,
    required this.onStopAll,
    required this.onResume,
    required this.onUnpair,
  });

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    return Drawer(
      child: SafeArea(
        child: Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          Container(
            margin: const EdgeInsets.all(12),
            padding: const EdgeInsets.all(16),
            decoration: BoxDecoration(gradient: Brand.gradient, borderRadius: BorderRadius.circular(24)),
            child: Row(children: [
              const Mascot(size: 56, color: Colors.white),
              const SizedBox(width: 12),
              Expanded(
                child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  const Text('KochuKunj', style: TextStyle(color: Colors.white, fontSize: 22, fontWeight: FontWeight.w800)),
                  const SizedBox(height: 4),
                  StatusPill(conn: conn),
                ]),
              ),
            ]),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(24, 8, 24, 6),
            child: Text('AGENTS', style: t.textTheme.labelSmall?.copyWith(letterSpacing: 1.2, fontWeight: FontWeight.w800, color: t.colorScheme.onSurfaceVariant)),
          ),
          Expanded(
            child: agents.isEmpty
                ? Padding(padding: const EdgeInsets.all(24), child: Text('No agents yet', style: t.textTheme.bodyMedium?.copyWith(color: t.colorScheme.outline)))
                : ListView(padding: const EdgeInsets.symmetric(horizontal: 12), children: [
                    for (final a in agents)
                      ListTile(
                        leading: MascotAvatar(name: (a['name'] as String?) ?? '?', size: 36),
                        title: Text((a['name'] as String?) ?? '?', style: const TextStyle(fontWeight: FontWeight.w600)),
                        onTap: () => onOpen(a),
                      ),
                  ]),
          ),
          const Divider(indent: 24, endIndent: 24),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 12),
            child: Column(children: [
              ListTile(leading: const Icon(Icons.refresh_rounded), title: const Text('Refresh'), onTap: onRefresh),
              if (stopped)
                ListTile(leading: const Icon(Icons.play_circle_rounded, color: Brand.mint), title: const Text('Resume agents'), onTap: onResume)
              else
                ListTile(
                  enabled: onStopAll != null,
                  leading: Icon(Icons.stop_circle_rounded, color: t.colorScheme.error),
                  title: const Text('Stop all agents'),
                  onTap: onStopAll,
                ),
              ListTile(leading: const Icon(Icons.verified_user_rounded), title: const Text('Approval rules'), onTap: () {
                final names = {for (final a in agents) a['id'] as String: (a['name'] as String?) ?? '?'};
                Navigator.pop(context);
                Navigator.push(context, MaterialPageRoute(builder: (_) => RulesScreen(conn: conn, agents: names)));
              }),
              ListTile(leading: const Icon(Icons.lock_rounded), title: const Text('App lock'), onTap: () {
                Navigator.pop(context);
                Navigator.push(context, MaterialPageRoute(builder: (_) => const LockSettingsScreen()));
              }),
              ListTile(leading: const Icon(Icons.link_off_rounded), title: const Text('Unpair this phone'), onTap: onUnpair),
            ]),
          ),
          const SizedBox(height: 8),
        ]),
      ),
    );
  }
}
