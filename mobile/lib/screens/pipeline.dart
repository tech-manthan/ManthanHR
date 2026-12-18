import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';
import 'candidate.dart';

/// MPipeline: one job at a time, a chip per stage with its count, and the
/// people in the chosen stage. Recruiters and up can move someone on.
class PipelineScreen extends StatefulWidget {
  const PipelineScreen({super.key, required this.session});
  final Session session;
  @override
  State<PipelineScreen> createState() => _PipelineScreenState();
}

class _PipelineScreenState extends State<PipelineScreen> {
  List<Map> _jobs = [];
  String? _jobId;
  List<Map> _apps = [];
  String? _stage;
  bool _loading = true;
  String? _err;

  @override
  void initState() {
    super.initState();
    _loadJobs();
  }

  Future<void> _loadJobs() async {
    setState(() { _loading = true; _err = null; });
    try {
      _jobs = (await Api.instance.get('/jobs') as List).cast<Map>();
      final open = _jobs.where((j) => j['status'] == 'open');
      _jobId ??= open.isNotEmpty ? '${open.first['id']}' : (_jobs.isNotEmpty ? '${_jobs.first['id']}' : null);
      await _loadApps();
    } catch (e) {
      if (mounted) setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _loadApps() async {
    if (_jobId == null) { _apps = []; return; }
    final list = (await Api.instance.get('/jobs/$_jobId/applications') as List).cast<Map>();
    if (mounted) setState(() { _apps = list; _stage ??= widget.session.stages.isNotEmpty ? widget.session.stages.first : null; });
  }

  Future<void> _move(Map a) async {
    final stages = widget.session.stages;
    final picked = await showModalBottomSheet<String>(
      context: context,
      builder: (context) => SafeArea(child: ListView(shrinkWrap: true, children: [
        Padding(padding: const EdgeInsets.all(16), child: Text('Move ${a['name']} to', style: const TextStyle(fontWeight: FontWeight.w600))),
        for (final s in stages) ListTile(title: Text(s), trailing: s == a['stage'] ? const Icon(Icons.check) : null, onTap: () => Navigator.pop(context, s)),
      ])),
    );
    if (picked == null || picked == a['stage']) return;
    final before = List<Map>.from(_apps);
    setState(() => _apps = [for (final x in _apps) x['application_id'] == a['application_id'] ? {...x, 'stage': picked} : x]);
    try {
      await Api.instance.put('/applications/${a['application_id']}/stage', {'stage': picked, 'note': ''});
      if (mounted) toast(context, '${a['name']} moved to $picked');
    } catch (e) {
      if (mounted) { setState(() => _apps = before); toast(context, '$e', error: true); }
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.session;
    final canMove = s.can('recruiter');
    Widget body;
    if (_loading && _jobs.isEmpty) {
      body = const Center(child: CircularProgressIndicator());
    } else if (_err != null) {
      body = Center(child: ErrorText(_err!, retry: _loadJobs));
    } else if (_jobs.isEmpty) {
      body = const Center(child: Text('No jobs yet. Add one on the web or desktop app.', style: TextStyle(color: muted)));
    } else {
      final inStage = _apps.where((a) => a['stage'] == _stage).toList()
        ..sort((a, b) => (b['score'] as num).compareTo(a['score'] as num));
      body = RefreshIndicator(
        onRefresh: _loadApps,
        child: ListView(padding: const EdgeInsets.all(16), children: [
          DropdownButtonFormField<String>(
            initialValue: _jobId,
            decoration: const InputDecoration(labelText: 'Job', border: OutlineInputBorder()),
            items: [for (final j in _jobs) DropdownMenuItem(value: '${j['id']}', child: Text('${j['title']}', overflow: TextOverflow.ellipsis))],
            onChanged: (v) async { setState(() { _jobId = v; _apps = []; }); await _loadApps(); },
          ),
          const SizedBox(height: 12),
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            child: Row(children: [
              for (final st in s.stages)
                Padding(
                  padding: const EdgeInsets.only(right: 8),
                  child: ChoiceChip(
                    label: Text('$st ${_apps.where((a) => a['stage'] == st).length}'),
                    selected: st == _stage,
                    onSelected: (_) => setState(() => _stage = st),
                  ),
                ),
            ]),
          ),
          const SizedBox(height: 12),
          if (inStage.isEmpty)
            const Padding(padding: EdgeInsets.all(24), child: Text('Nobody in this stage.', textAlign: TextAlign.center, style: TextStyle(color: muted)))
          else
            for (final a in inStage)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Panel(
                  padding: EdgeInsets.zero,
                  child: ListTile(
                    leading: Avatar(a['name'] as String?),
                    title: Text('${a['name']}', style: const TextStyle(fontWeight: FontWeight.w600)),
                    subtitle: Text([a['location'], if (a['years_experience'] != null) '${a['years_experience']} yrs'].where((x) => x != null && '$x'.isNotEmpty).join(' · ')),
                    trailing: Row(mainAxisSize: MainAxisSize.min, children: [
                      ScoreChip(a['score'] as num),
                      if (canMove) IconButton(tooltip: 'Move stage', icon: const Icon(Icons.swap_horiz), onPressed: () => _move(a)),
                    ]),
                    onTap: () => Navigator.push(context, MaterialPageRoute(builder: (_) => CandidateScreen(session: s, candidateId: '${a['candidate_id']}', applicationId: '${a['application_id']}'))).then((_) => _loadApps()),
                  ),
                ),
              ),
          if (!canMove) const Padding(padding: EdgeInsets.only(top: 8), child: Text('Your role can look but not move candidates.', style: TextStyle(color: muted, fontSize: 12))),
        ]),
      );
    }
    return Scaffold(appBar: AppBar(title: const Text('Pipeline')), body: body);
  }
}
