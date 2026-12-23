import 'dart:async';
import 'package:flutter/material.dart';
import '../net/connection.dart';
import 'mascot.dart';
import 'theme.dart';

class ChatScreen extends StatefulWidget {
  final RemoteConnection conn;
  final String agentId, name;
  /// Agent names by id: in a group chat, who wrote each message.
  final Map<String, String> names;
  /// Set for a group chat: the agents in it.
  final List<String>? members;
  const ChatScreen({super.key, required this.conn, required this.agentId, required this.name, this.names = const {}, this.members});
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

  Widget _bubble(ThemeData t, Map<String, dynamic> m) {
    final role = m['role'] as String?;
    final me = role == 'user';
    final sys = role == 'system';
    final cs = t.colorScheme;
    // In a group chat, each reply is from one of its agents.
    final author = widget.names[m['author']] ?? widget.name;
    if (role == 'event') {
      final text = (m['text'] as String?) ?? '';
      // Memory changes stand out a little, so you notice what the agent keeps.
      if (text.startsWith('remembered: ') || text.startsWith('forgot: ')) {
        return Center(
          child: Container(
            margin: const EdgeInsets.symmetric(vertical: 6),
            padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
            decoration: BoxDecoration(color: Brand.lavender.withValues(alpha: 0.14), borderRadius: BorderRadius.circular(99)),
            child: Row(mainAxisSize: MainAxisSize.min, children: [
              const Icon(Icons.psychology_rounded, size: 16, color: Brand.lavender),
              const SizedBox(width: 6),
              Flexible(
                child: Text.rich(
                  TextSpan(children: [TextSpan(text: '$author ', style: const TextStyle(fontWeight: FontWeight.w700)), TextSpan(text: text)]),
                  maxLines: 2, overflow: TextOverflow.ellipsis,
                  style: t.textTheme.bodySmall?.copyWith(color: cs.onSurface),
                ),
              ),
            ]),
          ),
        );
      }
      return Padding(
        padding: const EdgeInsets.symmetric(vertical: 4, horizontal: 24),
        child: Text.rich(
          TextSpan(children: [TextSpan(text: '$author ', style: const TextStyle(fontWeight: FontWeight.w700)), TextSpan(text: (m['text'] as String?) ?? '')]),
          textAlign: TextAlign.center, maxLines: 2, overflow: TextOverflow.ellipsis,
          style: t.textTheme.bodySmall?.copyWith(color: cs.onSurfaceVariant),
        ),
      );
    }
    final bubble = Container(
      margin: const EdgeInsets.symmetric(vertical: 4),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      constraints: BoxConstraints(maxWidth: MediaQuery.of(context).size.width * 0.75),
      decoration: BoxDecoration(
        gradient: me ? const LinearGradient(colors: [Color(0xFF8C7BFF), Color(0xFFA48BFF)]) : null,
        color: me ? null : sys ? cs.errorContainer : (t.brightness == Brightness.dark ? const Color(0xFF2A2640) : Colors.white),
        border: me || sys ? null : Border.all(color: cs.outlineVariant.withValues(alpha: 0.5)),
        borderRadius: BorderRadius.only(
          topLeft: const Radius.circular(20),
          topRight: const Radius.circular(20),
          bottomLeft: Radius.circular(me ? 20 : 6),
          bottomRight: Radius.circular(me ? 6 : 20),
        ),
      ),
      child: SelectableText((m['text'] as String?) ?? '', style: TextStyle(color: me ? Colors.white : sys ? cs.onErrorContainer : cs.onSurface, height: 1.35)),
    );
    if (me || sys) return Align(alignment: me ? Alignment.centerRight : Alignment.center, child: bubble);
    return Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
      MascotAvatar(name: author, size: 30),
      const SizedBox(width: 8),
      Flexible(
        child: widget.members == null
            ? bubble
            : Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Padding(padding: const EdgeInsets.only(left: 6, top: 4), child: Text(author, style: t.textTheme.labelSmall?.copyWith(fontWeight: FontWeight.w800, color: Brand.forName(author)))),
                bubble,
              ]),
      ),
    ]);
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final cs = t.colorScheme;
    final online = widget.conn.state == LinkState.online;
    return Scaffold(
      appBar: AppBar(
        titleSpacing: 0,
        title: Row(children: [
          widget.members == null
              ? MascotAvatar(name: widget.name, size: 38, mood: _thinking ? Mood.thinking : Mood.happy)
              : GroupAvatar(names: widget.members!.map((id) => widget.names[id] ?? '?').toList(), size: 38),
          const SizedBox(width: 10),
          Expanded(
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text(widget.name, overflow: TextOverflow.ellipsis),
              Text(
                !online ? 'Reconnecting…' : _thinking ? 'Thinking…' : 'Online',
                style: t.textTheme.labelSmall?.copyWith(color: !online ? cs.outline : _thinking ? Brand.lavender : Brand.mint, fontWeight: FontWeight.w700),
              ),
            ]),
          ),
        ]),
        actions: [if (_thinking) IconButton(tooltip: widget.members == null ? 'Stop this agent' : 'Stop the group', icon: Icon(Icons.stop_circle_rounded, color: cs.error), onPressed: _cancel)],
      ),
      body: Column(children: [
        if (!online) const LinearProgressIndicator(minHeight: 2),
        Expanded(
          child: _messages.isEmpty && !_thinking
              ? Center(
                  child: Column(mainAxisSize: MainAxisSize.min, children: [
                    Mascot(size: 110, color: Brand.forName(widget.name)),
                    const SizedBox(height: 14),
                    Text(widget.members == null ? 'Say hello to ${widget.name}!' : 'Ask the group for something', style: t.textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700)),
                    if (widget.members != null)
                      Padding(padding: const EdgeInsets.only(top: 6), child: Text('The lead splits the work. @mention an agent to ask it directly.', style: t.textTheme.bodySmall?.copyWith(color: cs.onSurfaceVariant))),
                  ]),
                )
              : ListView.builder(
                  controller: _scroll,
                  padding: const EdgeInsets.fromLTRB(12, 12, 12, 12),
                  itemCount: _messages.length + (_thinking ? 1 : 0),
                  itemBuilder: (c, i) {
                    if (i == _messages.length) {
                      return Padding(
                        padding: const EdgeInsets.symmetric(vertical: 4),
                        child: Row(children: [
                          MascotAvatar(name: widget.name, size: 30, mood: Mood.thinking),
                          const SizedBox(width: 8),
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 14),
                            decoration: BoxDecoration(color: Brand.lavender.withValues(alpha: 0.12), borderRadius: BorderRadius.circular(20)),
                            child: const TypingDots(color: Brand.lavender),
                          ),
                        ]),
                      );
                    }
                    return _bubble(t, _messages[i]);
                  },
                ),
        ),
        for (final p in _perms.values)
          Container(
            margin: const EdgeInsets.fromLTRB(12, 0, 12, 8),
            padding: const EdgeInsets.all(14),
            decoration: BoxDecoration(color: Brand.butter.withValues(alpha: 0.22), borderRadius: BorderRadius.circular(22)),
            child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Row(children: [
                const Mascot(size: 36, mood: Mood.worried, color: Brand.butter),
                const SizedBox(width: 10),
                Expanded(child: Text('Permission needed', style: t.textTheme.titleSmall?.copyWith(fontWeight: FontWeight.w800))),
              ]),
              const SizedBox(height: 6),
              Text((p['title'] as String?) ?? ''),
              const SizedBox(height: 10),
              Wrap(spacing: 8, runSpacing: 8, children: [
                for (final o in (p['options'] as List).cast<Map<String, dynamic>>())
                  (o['kind'] as String).startsWith('allow')
                      ? FilledButton(onPressed: online ? () => _decide(p['request_id'] as String, o['id'] as String) : null, child: Text(o['name'] as String))
                      : OutlinedButton(onPressed: online ? () => _decide(p['request_id'] as String, o['id'] as String) : null, child: Text(o['name'] as String)),
              ]),
            ]),
          ),
        if (_error != null)
          Padding(padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 4), child: Text(_error!, style: TextStyle(color: cs.error))),
        SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 6, 12, 10),
            child: Row(crossAxisAlignment: CrossAxisAlignment.end, children: [
              Expanded(
                child: TextField(
                  controller: _input,
                  minLines: 1,
                  maxLines: 5,
                  textInputAction: TextInputAction.newline,
                  decoration: InputDecoration(hintText: 'Message ${widget.name}…'),
                ),
              ),
              const SizedBox(width: 8),
              DecoratedBox(
                decoration: BoxDecoration(gradient: online ? Brand.gradient : null, color: online ? null : cs.surfaceContainerHighest, shape: BoxShape.circle),
                child: IconButton(onPressed: online ? _send : null, icon: const Icon(Icons.arrow_upward_rounded), color: Colors.white, iconSize: 26, padding: const EdgeInsets.all(12)),
              ),
            ]),
          ),
        ),
      ]),
    );
  }
}
