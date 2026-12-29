import 'package:material_ui/material_ui.dart';

import '../api.dart';
import 'shell.dart';

const kindLabel = {'job': 'Open a job', 'offer': 'Send an offer', 'shortlist': 'Shortlist'};

/// MApprovals: what waits on the signed-in person's approval, with Approve
/// and Turn down, for hiring managers on the go.
class ApprovalsScreen extends StatelessWidget {
  const ApprovalsScreen({super.key});

  @override
  Widget build(BuildContext context) => Scaffold(
        appBar: AppBar(title: const Text('Approvals')),
        body: Loader<List<Map>>(
          load: () async => ((await Api.instance.get('/approvals') as Map)['waiting_on_me'] as List).cast<Map>(),
          builder: (context, items, reload) => items.isEmpty
              ? ListView(children: const [Padding(padding: EdgeInsets.all(24), child: Text('Nothing is waiting on your approval.', textAlign: TextAlign.center))])
              : ListView(padding: const EdgeInsets.all(12), children: [for (final w in items) _Card(w: w, onDone: reload)]),
        ),
      );
}

class _Card extends StatefulWidget {
  const _Card({required this.w, required this.onDone});
  final Map w;
  final Future<void> Function() onDone;
  @override
  State<_Card> createState() => _CardState();
}

class _CardState extends State<_Card> {
  final _comment = TextEditingController();
  bool _busy = false;
  String? _err;

  Future<void> _decide(bool approve) async {
    setState(() { _busy = true; _err = null; });
    try {
      await Api.instance.post('/approvals/${widget.w['id']}/decide', {'approve': approve, 'comment': _comment.text.trim()});
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(approve ? 'Approved' : 'Turned down')));
      await widget.onDone();
    } catch (e) {
      if (mounted) setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final w = widget.w;
    return Card(child: Padding(padding: const EdgeInsets.all(12), child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
      Text(kindLabel[w['kind']] ?? '${w['kind']}', style: Theme.of(context).textTheme.labelMedium),
      Text('${w['title'] ?? ''}', style: Theme.of(context).textTheme.titleMedium),
      if (w['requested_by'] != null) Text('Asked by ${w['requested_by']}'),
      if ('${w['note'] ?? ''}'.isNotEmpty) Padding(padding: const EdgeInsets.only(top: 4), child: Text('${w['note']}')),
      const SizedBox(height: 8),
      TextField(controller: _comment, decoration: const InputDecoration(labelText: 'Comment (optional)')),
      if (_err != null) Padding(padding: const EdgeInsets.only(top: 8), child: Text(_err!, style: const TextStyle(color: Color(0xFFB42318)))),
      const SizedBox(height: 8),
      Row(children: [
        FilledButton(onPressed: _busy ? null : () => _decide(true), child: const Text('Approve')),
        const SizedBox(width: 8),
        OutlinedButton(onPressed: _busy ? null : () => _decide(false), child: const Text('Turn down')),
      ]),
    ])));
  }
}
