import 'package:flutter/material.dart';
import '../net/connection.dart';
import 'lock.dart';

/// Approval rules, as on the desktop: a kind of action that is always or never allowed, for one agent or
/// all. Each change asks for the owner's fingerprint, face or PIN before it is saved.
class RulesScreen extends StatefulWidget {
  final RemoteConnection conn;
  /// Agent names by id.
  final Map<String, String> agents;
  const RulesScreen({super.key, required this.conn, required this.agents});
  @override
  State<RulesScreen> createState() => _RulesScreenState();
}

const kinds = <String, String>{
  'browser.navigate': 'Open web pages',
  'browser.type': 'Type in web pages',
  'Bash': 'Run shell commands',
  'Read': 'Read files',
  'Write': 'Create files',
  'Edit': 'Edit files',
  'WebFetch': 'Fetch web pages',
  'WebSearch': 'Search the web',
};
String kindName(String k) => kinds[k] ?? k;

class _RulesScreenState extends State<RulesScreen> {
  List<Map<String, dynamic>>? _rules;
  String? _error;
  bool _saving = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final r = await widget.conn.rpc('GET', '/api/approval-rules');
      if (!mounted) return;
      setState(() {
        _error = r.ok ? null : 'Could not load rules (${r.status})';
        if (r.ok) _rules = (r.body as List).cast<Map<String, dynamic>>();
      });
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _save(List<Map<String, dynamic>> next, String why) async {
    if (_saving) return;
    if (!await LockSettings.authenticate(why)) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(const SnackBar(content: Text('Not changed: could not verify it is you.')));
      return;
    }
    setState(() => _saving = true);
    try {
      final r = await widget.conn.rpc('PUT', '/api/approval-rules', next);
      if (!mounted) return;
      if (r.ok) {
        setState(() { _rules = (r.body as List).cast<Map<String, dynamic>>(); _error = null; });
      } else {
        setState(() => _error = 'Could not save (${r.status})');
      }
    } on RemoteException catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  bool _same(Map<String, dynamic> a, Map<String, dynamic> b) => a['agent'] == b['agent'] && a['kind'] == b['kind'];
  String _agentName(Object? id) => id == null ? 'All agents' : (widget.agents[id] ?? 'Deleted agent');

  Future<void> _add() async {
    final r = await showModalBottomSheet<Map<String, dynamic>>(context: context, isScrollControlled: true, builder: (_) => _AddRule(agents: widget.agents));
    if (r == null) return;
    final rules = [...?_rules]..removeWhere((x) => _same(x, r));
    await _save([...rules, r], 'Add an approval rule');
  }

  @override
  Widget build(BuildContext context) {
    final t = Theme.of(context);
    final rules = _rules;
    return Scaffold(
      appBar: AppBar(title: const Text('Approval rules')),
      floatingActionButton: rules == null ? null : FloatingActionButton.extended(onPressed: _saving ? null : _add, icon: const Icon(Icons.add_rounded), label: const Text('Add rule')),
      body: RefreshIndicator(
        onRefresh: _load,
        child: ListView(padding: const EdgeInsets.fromLTRB(16, 8, 16, 96), children: [
          Text('Actions that are always or never allowed, instead of asking each time. "Always allow" on a request adds a rule here. Blocked actions and the emergency stop still win.',
              style: t.textTheme.bodyMedium?.copyWith(color: t.colorScheme.onSurfaceVariant)),
          const SizedBox(height: 12),
          if (_error != null) Padding(padding: const EdgeInsets.only(bottom: 8), child: Text(_error!, style: TextStyle(color: t.colorScheme.error))),
          if (rules == null && _error == null) const Padding(padding: EdgeInsets.all(32), child: Center(child: CircularProgressIndicator())),
          if (rules != null && rules.isEmpty)
            const Padding(padding: EdgeInsets.all(32), child: Center(child: Text('No rules yet. Agents ask before each action that needs approval.', textAlign: TextAlign.center))),
          for (final r in rules ?? const <Map<String, dynamic>>[])
            Card(
              child: ListTile(
                title: Text(kindName(r['kind'] as String)),
                subtitle: Text(_agentName(r['agent'])),
                trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                  DropdownButton<String>(
                    value: r['decision'] as String,
                    underline: const SizedBox.shrink(),
                    items: const [DropdownMenuItem(value: 'allow', child: Text('Always allow')), DropdownMenuItem(value: 'deny', child: Text('Never allow'))],
                    onChanged: _saving ? null : (v) {
                      if (v == null || v == r['decision']) return;
                      _save([for (final x in rules!) _same(x, r) ? {...x, 'decision': v} : x], 'Change an approval rule');
                    },
                  ),
                  IconButton(tooltip: 'Remove rule', icon: const Icon(Icons.delete_outline_rounded),
                      onPressed: _saving ? null : () => _save([for (final x in rules!) if (!_same(x, r)) x], 'Remove an approval rule')),
                ]),
              ),
            ),
        ]),
      ),
    );
  }
}

class _AddRule extends StatefulWidget {
  final Map<String, String> agents;
  const _AddRule({required this.agents});
  @override
  State<_AddRule> createState() => _AddRuleState();
}

class _AddRuleState extends State<_AddRule> {
  String? _agent;
  String _kind = 'browser.navigate';
  String _decision = 'allow';
  final _custom = TextEditingController();

  @override
  void dispose() {
    _custom.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final custom = _kind == '';
    return Padding(
      padding: EdgeInsets.fromLTRB(20, 20, 20, 20 + MediaQuery.of(context).viewInsets.bottom),
      child: Column(mainAxisSize: MainAxisSize.min, crossAxisAlignment: CrossAxisAlignment.stretch, children: [
        Text('Add a rule', style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700)),
        const SizedBox(height: 12),
        DropdownButtonFormField<String?>(
          initialValue: _agent,
          decoration: const InputDecoration(labelText: 'Agent'),
          items: [const DropdownMenuItem<String?>(value: null, child: Text('All agents')), for (final e in widget.agents.entries) DropdownMenuItem<String?>(value: e.key, child: Text(e.value))],
          onChanged: (v) => setState(() => _agent = v),
        ),
        const SizedBox(height: 8),
        DropdownButtonFormField<String>(
          initialValue: _kind,
          decoration: const InputDecoration(labelText: 'Action'),
          items: [for (final e in kinds.entries) DropdownMenuItem(value: e.key, child: Text(e.value)), const DropdownMenuItem(value: '', child: Text('Another tool…'))],
          onChanged: (v) => setState(() => _kind = v ?? 'browser.navigate'),
        ),
        if (custom) ...[
          const SizedBox(height: 8),
          TextField(controller: _custom, decoration: const InputDecoration(labelText: 'Tool name', helperText: 'As a permission request starts, such as Bash or Read')),
        ],
        const SizedBox(height: 8),
        DropdownButtonFormField<String>(
          initialValue: _decision,
          decoration: const InputDecoration(labelText: 'Decision'),
          items: const [DropdownMenuItem(value: 'allow', child: Text('Always allow')), DropdownMenuItem(value: 'deny', child: Text('Never allow'))],
          onChanged: (v) => setState(() => _decision = v ?? 'allow'),
        ),
        const SizedBox(height: 16),
        FilledButton(
          onPressed: () {
            final kind = custom ? _custom.text.trim() : _kind;
            if (kind.isEmpty) return;
            Navigator.pop(context, {'agent': _agent, 'kind': kind, 'decision': _decision});
          },
          child: const Text('Add'),
        ),
      ]),
    );
  }
}
