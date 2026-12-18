import 'dart:async';

import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';
import 'candidate.dart';
import 'join.dart';
import 'shell.dart';

/// MHome: greeting, two numbers, the next interview and top matches.
class HomeScreen extends StatelessWidget {
  const HomeScreen({super.key, required this.session, required this.openTab});
  final Session session;
  final void Function(String) openTab;

  Future<Map<String, dynamic>> _load() async {
    final now = DateTime.now();
    final start = DateTime(now.year, now.month, now.day);
    final jobs = (await Api.instance.get('/jobs') as List).cast<Map>();
    final open = jobs.where((j) => j['status'] == 'open').toList();
    final apps = <Map>[];
    for (final j in open.take(5)) {
      final list = (await Api.instance.get('/jobs/${j['id']}/applications') as List).cast<Map>();
      for (final a in list) {
        apps.add({...a, 'job_title': j['title'], 'job_id': j['id']});
      }
    }
    apps.sort((a, b) => (b['score'] as num).compareTo(a['score'] as num));
    final weekAgo = now.subtract(const Duration(days: 7));
    final newCount = apps.where((a) => (parseTime(a['applied_at']) ?? now).isAfter(weekAgo)).length;
    List<Map> today = [];
    if (session.on('interviews.scheduling')) {
      final q = '?from=${Uri.encodeComponent(start.toUtc().toIso8601String())}&to=${Uri.encodeComponent(start.add(const Duration(days: 1)).toUtc().toIso8601String())}';
      today = (await Api.instance.get('/interviews$q') as List).cast<Map>().where((i) => i['status'] == 'scheduled').toList();
      today.sort((a, b) => '${a['starts_at']}'.compareTo('${b['starts_at']}'));
    }
    return {'top': apps.take(5).toList(), 'new': newCount, 'today': today};
  }

  @override
  Widget build(BuildContext context) {
    final name = '${session.user['name'] ?? ''}'.split(' ').first;
    return Scaffold(
      appBar: AppBar(
        title: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(greeting(DateTime.now()), style: const TextStyle(fontSize: 13, color: muted)),
          Text(name, style: const TextStyle(fontWeight: FontWeight.w700)),
        ]),
        actions: [
          PopupMenuButton<String>(
            icon: Avatar(session.user['name'] as String?, size: 32),
            onSelected: (v) { if (v == 'out') session.signOut(); },
            itemBuilder: (_) => [
              PopupMenuItem(enabled: false, child: Text('${session.org['name'] ?? ''}')),
              const PopupMenuItem(value: 'out', child: Text('Sign out')),
            ],
          ),
          const SizedBox(width: 8),
        ],
      ),
      body: Loader<Map<String, dynamic>>(
        load: _load,
        builder: (context, d, reload) {
          final today = (d['today'] as List).cast<Map>();
          final top = (d['top'] as List).cast<Map>();
          final next = today.cast<Map?>().firstWhere((i) => (parseTime(i!['ends_at']) ?? parseTime(i['starts_at'])!.add(Duration(minutes: (i['duration_min'] as num?)?.toInt() ?? 30))).isAfter(DateTime.now()), orElse: () => null);
          return ListView(padding: const EdgeInsets.all(16), children: [
            Row(children: [
              Expanded(child: _Stat(label: 'New applicants', value: '${d['new']}', sub: 'In the last 7 days')),
              const SizedBox(width: 12),
              Expanded(child: _Stat(label: 'Interviews today', value: '${today.length}', sub: today.isEmpty ? 'None today' : 'Next at ${timeOf(parseTime(today.first['starts_at'])!)}')),
            ]),
            if (next != null) ...[const SizedBox(height: 12), _NextCall(interview: next, session: session)],
            const SizedBox(height: 20),
            Row(children: [
              const Expanded(child: Text('Top matches', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 16))),
              TextButton(onPressed: () => openTab('Candidates'), child: const Text('See all')),
            ]),
            if (top.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('No applicants yet. Add some from the web app or your careers page.', textAlign: TextAlign.center, style: TextStyle(color: muted))),
            for (final a in top)
              Card(
                elevation: 0,
                shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12), side: const BorderSide(color: line)),
                child: ListTile(
                  leading: Avatar(a['name'] as String?),
                  title: Text('${a['name']}', style: const TextStyle(fontWeight: FontWeight.w600)),
                  subtitle: Text('${a['job_title']}'),
                  trailing: ScoreChip(a['score'] as num),
                  onTap: () => Navigator.push(context, MaterialPageRoute(builder: (_) => CandidateScreen(session: session, candidateId: '${a['candidate_id']}', applicationId: '${a['application_id']}'))).then((_) => reload()),
                ),
              ),
          ]);
        },
      ),
    );
  }
}

class _Stat extends StatelessWidget {
  const _Stat({required this.label, required this.value, required this.sub});
  final String label, value, sub;
  @override
  Widget build(BuildContext context) => Panel(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text(label, style: const TextStyle(color: muted, fontSize: 13)),
          const SizedBox(height: 4),
          Text(value, style: const TextStyle(fontSize: 28, fontWeight: FontWeight.w700)),
          Text(sub, style: const TextStyle(color: muted, fontSize: 12)),
        ]),
      );
}

class _NextCall extends StatefulWidget {
  const _NextCall({required this.interview, required this.session});
  final Map interview;
  final Session session;
  @override
  State<_NextCall> createState() => _NextCallState();
}

class _NextCallState extends State<_NextCall> {
  Timer? _t;
  @override
  void initState() {
    super.initState();
    _t = Timer.periodic(const Duration(seconds: 30), (_) => setState(() {}));
  }

  @override
  void dispose() {
    _t?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final i = widget.interview;
    final start = parseTime(i['starts_at'])!;
    final canJoin = i['mode'] == 'video' && start.difference(DateTime.now()).inMinutes <= 15;
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(color: side, borderRadius: BorderRadius.circular(12)),
      child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
        Text(startsIn(start, DateTime.now()), style: const TextStyle(color: Color(0xFFA5B4FC), fontSize: 13)),
        const SizedBox(height: 4),
        Text('${i['title']}', style: const TextStyle(color: Colors.white, fontSize: 17, fontWeight: FontWeight.w600)),
        const SizedBox(height: 12),
        if (i['mode'] == 'video')
          FilledButton.icon(
            onPressed: canJoin ? () => Navigator.push(context, MaterialPageRoute(builder: (_) => JoinScreen(interviewId: '${i['id']}'))) : null,
            icon: const Icon(Icons.videocam_outlined),
            label: Text(canJoin ? 'Join call' : 'Opens 15 minutes before'),
          )
        else
          Text(i['mode'] == 'phone' ? 'Phone call' : 'In person${i['location'] != null ? ' at ${i['location']}' : ''}', style: const TextStyle(color: Colors.white70)),
      ]),
    );
  }
}
