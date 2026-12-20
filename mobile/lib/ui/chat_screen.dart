import 'dart:async';
import 'package:flutter/material.dart';
import '../net/connection.dart';

class ChatScreen extends StatefulWidget {
  final RemoteConnection conn;
  final String agentId, name;
  const ChatScreen({super.key, required this.conn, required this.agentId, required this.name});
  @override
  State<ChatScreen> createState() => _ChatScreenState();
}

class _ChatScreenState extends State<ChatScreen> {
  final _messages = <Map<String, dynamic>>[];
  final _perms = <String, Map<String, dynamic>>{};
  final _input = TextEditingController();
  final _scroll = ScrollController();
  bool _thinking = false;
  String? _error;
  StreamSubscription<Map<String, dynamic>>? _sub;

  @override
  void initState() {
    super.initState();
    _sub = widget.conn.events.listen(_onEvent);
    widget.conn.addListener(_onLink);
    _load();
  }

  LinkState? _seen;
  void _onLink() {
    final s = widget.conn.state;
    if (s == LinkState.online && _seen != LinkState.online) _load(); // after a drop, catch up
    _seen = s;
    if (mounted) setState(() {});
  }

  Future<void> _load() async {
    try {
      final m = await widget.conn.rpc('GET', '/api/agents/${widget.agentId}/messages');
      final p = await widget.conn.rpc('GET', '/api/agents/${widget.agentId}/permissions');
      if (!mounted) return;
      setState(() {
        if (m.ok) { _messages..clear()..addAll((m.body as List).cast<Map<String, dynamic>>()); }
        _perms.clear();
        if (p.ok) { for (final x in (p.body as List).cast<Map<String, dynamic>>()) { _perms[x['request_id'] as String] = x; } }
        _error = m.ok ? null : 'Could not load messages (${m.status}).';
      });
      _toEnd();
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  void _onEvent(Map<String, dynamic> e) {
    if (!mounted) return;
    final mine = e['agent_id'] == widget.agentId;
    setState(() {
      switch (e['type']) {
        case 'message' when mine:
          final i = _messages.indexWhere((m) => m['id'] == e['id']);
          i >= 0 ? _messages[i] = e : _messages.add(e);
        case 'thinking' when mine:
          _thinking = e['on'] == true;
        case 'permission' when mine:
          _perms[e['request_id'] as String] = e;
        case 'permission_resolved' when mine:
          _perms.remove(e['request_id']);
        case 'error' when mine:
          _error = e['error'] as String?;
      }
    });
    if (e['type'] == 'message' && mine) _toEnd();
  }

  void _toEnd() => WidgetsBinding.instance.addPostFrameCallback((_) {
        if (_scroll.hasClients) _scroll.animateTo(_scroll.position.maxScrollExtent, duration: const Duration(milliseconds: 200), curve: Curves.easeOut);
      });

  Future<void> _send() async {
    final text = _input.text.trim();
    if (text.isEmpty) return;
    _input.clear();
    try {
      final r = await widget.conn.rpc('POST', '/api/agents/${widget.agentId}/messages', {'text': text});
      if (!r.ok && mounted) setState(() => _error = 'Could not send (${r.status}).');
    } on RemoteException catch (e) {
      if (mounted) setState(() { _error = e.message; _input.text = text; });
    }
  }

  Future<void> _decide(String requestId, String? optionId) async {
    try {
      await widget.conn.rpc('POST', '/api/permissions/$requestId', {'option_id': optionId});
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _cancel() async {
    try {
      await widget.conn.rpc('POST', '/api/agents/${widget.agentId}/cancel', {});
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  @override
  void dispose() {
    widget.conn.removeListener(_onLink);
    _sub?.cancel();
    _input.dispose();
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final online = widget.conn.state == LinkState.online;
    return Scaffold(
      appBar: AppBar(title: Text(widget.name), actions: [if (_thinking) IconButton(tooltip: 'Stop this agent', icon: const Icon(Icons.stop), onPressed: _cancel)]),
      body: Column(children: [
        if (!online) const LinearProgressIndicator(),
        Expanded(
          child: ListView.builder(
            controller: _scroll,
            padding: const EdgeInsets.all(12),
            itemCount: _messages.length + (_thinking ? 1 : 0),
            itemBuilder: (c, i) {
              if (i == _messages.length) return const Padding(padding: EdgeInsets.all(8), child: Align(alignment: Alignment.centerLeft, child: Text('Thinking…')));
              final m = _messages[i];
              final role = m['role'] as String?;
              final me = role == 'user';
              final sys = role == 'system';
              return Align(
                alignment: me ? Alignment.centerRight : Alignment.centerLeft,
                child: Container(
                  margin: const EdgeInsets.symmetric(vertical: 4),
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  constraints: BoxConstraints(maxWidth: MediaQuery.of(context).size.width * 0.85),
                  decoration: BoxDecoration(
                    color: sys ? t.colorScheme.errorContainer : me ? t.colorScheme.primaryContainer : t.colorScheme.surfaceContainerHighest,
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: SelectableText((m['text'] as String?) ?? ''),
                ),
              );
            },
          ),
        ),
        for (final p in _perms.values)
          Card(
            margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
            color: t.colorScheme.tertiaryContainer,
            child: Padding(
              padding: const EdgeInsets.all(12),
              child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text('Permission needed', style: t.textTheme.labelLarge),
                const SizedBox(height: 4),
                Text((p['title'] as String?) ?? ''),
                const SizedBox(height: 8),
                Wrap(spacing: 8, children: [
                  for (final o in (p['options'] as List).cast<Map<String, dynamic>>())
                    (o['kind'] as String).startsWith('allow')
                        ? FilledButton(onPressed: online ? () => _decide(p['request_id'] as String, o['id'] as String) : null, child: Text(o['name'] as String))
                        : OutlinedButton(onPressed: online ? () => _decide(p['request_id'] as String, o['id'] as String) : null, child: Text(o['name'] as String)),
                ]),
              ]),
            ),
          ),
        if (_error != null) Padding(padding: const EdgeInsets.symmetric(horizontal: 12), child: Text(_error!, style: TextStyle(color: t.colorScheme.error))),
        SafeArea(
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 4, 12, 8),
            child: Row(children: [
              Expanded(child: TextField(controller: _input, minLines: 1, maxLines: 5, textInputAction: TextInputAction.newline, decoration: InputDecoration(hintText: 'Message ${widget.name}', border: const OutlineInputBorder(borderRadius: BorderRadius.all(Radius.circular(24))), contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10)))),
              const SizedBox(width: 8),
              IconButton.filled(onPressed: online ? _send : null, icon: const Icon(Icons.send)),
            ]),
          ),
        ),
      ]),
    );
  }
}
