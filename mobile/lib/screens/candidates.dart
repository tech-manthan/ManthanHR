import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';
import 'candidate.dart';
import 'shell.dart';

/// MCandidates: pick a job, search, and see applicants ranked by score.
class CandidatesScreen extends StatefulWidget {
  const CandidatesScreen({super.key, required this.session});
  final Session session;
  @override
  State<CandidatesScreen> createState() => _CandidatesScreenState();
}

class _CandidatesScreenState extends State<CandidatesScreen> {
  List<Map> _jobs = [];
  String? _job;
  String _q = '';
  String _filter = 'All';
  final _key = GlobalKey<LoaderState<List<Map>>>();

  Future<List<Map>> _load() async {
    if (_jobs.isEmpty) {
      _jobs = (await Api.instance.get('/jobs') as List).cast<Map>().where((j) => j['status'] != 'closed').toList();
      _job ??= _jobs.isNotEmpty ? '${_jobs.first['id']}' : null;
    }
    if (_job == null) return [];
    return (await Api.instance.get('/jobs/$_job/applications') as List).cast<Map>();
  }

  @override
  Widget build(BuildContext context) {
    final stages = ['All', '80+', ...widget.session.stages];
    return Scaffold(
      appBar: AppBar(title: const Text('Candidates', style: TextStyle(fontWeight: FontWeight.w700))),
      body: Loader<List<Map>>(
        key: _key,
        load: _load,
        builder: (context, apps, reload) {
          final q = _q.toLowerCase();
          final list = apps.where((a) {
            if (q.isNotEmpty && !'${a['name']} ${a['email'] ?? ''} ${(a['skills'] as List?)?.join(' ') ?? ''}'.toLowerCase().contains(q)) return false;
            if (_filter == '80+') return (a['score'] as num) >= 80;
            if (_filter != 'All') return a['stage'] == _filter;
            return true;
          }).toList();
          return ListView(padding: const EdgeInsets.all(16), children: [
            if (_jobs.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('No open jobs yet. Add one from the web app.', textAlign: TextAlign.center, style: TextStyle(color: muted)))
            else ...[
              DropdownButtonFormField<String>(
                initialValue: _job,
                isExpanded: true,
                decoration: const InputDecoration(labelText: 'Job'),
                items: [for (final j in _jobs) DropdownMenuItem(value: '${j['id']}', child: Text('${j['title']}', overflow: TextOverflow.ellipsis))],
                onChanged: (v) { setState(() => _job = v); _key.currentState?.reload(); },
              ),
              const SizedBox(height: 12),
              TextField(decoration: const InputDecoration(prefixIcon: Icon(Icons.search), hintText: 'Search name, email or skill'), onChanged: (v) => setState(() => _q = v)),
              const SizedBox(height: 12),
              SizedBox(
                height: 36,
                child: ListView(scrollDirection: Axis.horizontal, children: [
                  for (final s in stages) Padding(padding: const EdgeInsets.only(right: 8), child: ChoiceChip(label: Text(s == '80+' ? 'Score 80+' : s), selected: _filter == s, onSelected: (_) => setState(() => _filter = s))),
                ]),
              ),
              const SizedBox(height: 8),
              Text('${list.length} of ${apps.length}', style: const TextStyle(color: muted, fontSize: 12)),
              for (final a in list)
                Card(
                  elevation: 0,
                  margin: const EdgeInsets.only(top: 8),
                  shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12), side: const BorderSide(color: line)),
                  child: ListTile(
                    leading: Avatar(a['name'] as String?),
                    title: Text('${a['name']}', style: const TextStyle(fontWeight: FontWeight.w600)),
                    subtitle: Text([a['stage'], a['location'], if (a['years_experience'] != null) '${a['years_experience']} yrs'].where((x) => x != null).join(' · ')),
                    trailing: ScoreChip(a['score'] as num),
                    onTap: () => Navigator.push(context, MaterialPageRoute(builder: (_) => CandidateScreen(session: widget.session, candidateId: '${a['candidate_id']}', applicationId: '${a['application_id']}'))).then((_) => reload()),
                  ),
                ),
              const SizedBox(height: 16),
              const Text('ManthanHR never collects LinkedIn data. Profile links open in your browser for you to contact people yourself.', textAlign: TextAlign.center, style: TextStyle(color: muted, fontSize: 12)),
            ],
          ]);
        },
      ),
    );
  }
}
