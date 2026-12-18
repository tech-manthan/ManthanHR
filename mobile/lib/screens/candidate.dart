import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';
import 'schedule.dart';
import 'shell.dart';

/// MCandidate: score and why, stage, AI interview notes and contact.
/// Contacting someone opens your own mail, phone or WhatsApp app; ManthanHR
/// never sends anything by itself.
class CandidateScreen extends StatelessWidget {
  const CandidateScreen({super.key, required this.session, required this.candidateId, this.applicationId});
  final Session session;
  final String candidateId;
  final String? applicationId;

  Future<Map<String, dynamic>> _load() async {
    final d = (await Api.instance.get('/candidates/$candidateId') as Map).cast<String, dynamic>();
    final apps = (d['applications'] as List).cast<Map>();
    final app = apps.cast<Map?>().firstWhere((a) => '${a!['id']}' == applicationId, orElse: () => apps.isEmpty ? null : apps.first);
    final notes = <Map>[];
    if (app != null && session.on('interviews.scheduling')) {
      final ivs = (await Api.instance.get('/interviews?application_id=${app['id']}') as List).cast<Map>();
      for (final iv in ivs) {
        try {
          final n = (await Api.instance.get('/interviews/${iv['id']}/notes') as List).cast<Map>();
          notes.addAll(n.where((x) => x['kind'] == 'summary').map((x) => {...x, 'title': iv['title']}));
        } catch (_) {/* notes need the agent flag */}
      }
    }
    return {...d, 'app': app, 'notes': notes};
  }

  Future<void> _open(BuildContext context, Uri uri) async {
    if (!await launchUrl(uri, mode: LaunchMode.externalApplication) && context.mounted) toast(context, "Couldn't open that on this phone.", error: true);
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Candidate')),
      body: Loader<Map<String, dynamic>>(
        load: _load,
        builder: (context, d, reload) {
          final c = (d['candidate'] as Map).cast<String, dynamic>();
          final app = d['app'] as Map?;
          final detail = (app?['score_detail'] as Map?) ?? {};
          final matched = ((detail['matched_required'] as List?) ?? []).cast<Object>();
          final missing = ((detail['missing_required'] as List?) ?? []).cast<Object>();
          final reasons = ((detail['reasons'] as List?) ?? []).cast<Object>();
          final notes = (d['notes'] as List).cast<Map>();
          return ListView(padding: const EdgeInsets.all(16), children: [
            Row(children: [
              Avatar(c['name'] as String?, size: 56),
              const SizedBox(width: 12),
              Expanded(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                Text('${c['name']}', style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w700)),
                if (app != null) Text('${app['job_title']} · ${app['stage']} stage', style: const TextStyle(color: muted)),
              ])),
              if (app != null) ScoreChip(app['score'] as num, big: true),
            ]),
            const SizedBox(height: 16),
            if (app != null && session.can('recruiter'))
              Row(children: [
                if (session.on('interviews.scheduling')) Expanded(child: FilledButton(onPressed: () => Navigator.push(context, MaterialPageRoute(builder: (_) => NewInterviewScreen(session: session, applicationId: '${app['id']}', name: '${c['name']}'))).then((_) => reload()), child: const Text('Schedule'))),
                if (session.on('interviews.scheduling')) const SizedBox(width: 12),
                Expanded(child: OutlinedButton(onPressed: () => _move(context, app, reload), child: const Text('Move stage'))),
              ]),
            const SizedBox(height: 16),
            Panel(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              const Text('Why this score', style: TextStyle(fontWeight: FontWeight.w700)),
              const SizedBox(height: 8),
              if (matched.isNotEmpty) Text('Has: ${matched.join(', ')}'),
              if (missing.isNotEmpty) Text('Missing: ${missing.join(', ')}', style: const TextStyle(color: Color(0xFFB54708))),
              for (final r in reasons) Padding(padding: const EdgeInsets.only(top: 4), child: Text('• $r', style: const TextStyle(color: muted))),
              if (matched.isEmpty && missing.isEmpty && reasons.isEmpty) const Text('No details for this score.', style: TextStyle(color: muted)),
            ])),
            if (notes.isNotEmpty) ...[
              const SizedBox(height: 12),
              Panel(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                const Text('AI interview notes', style: TextStyle(fontWeight: FontWeight.w700)),
                for (final n in notes) Padding(padding: const EdgeInsets.only(top: 8), child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                  Text('${n['title']}', style: const TextStyle(color: muted, fontSize: 12)),
                  Text('${n['body']}'),
                ])),
                const SizedBox(height: 8),
                const Text('Notes from an AI note-taker. People make every hiring decision.', style: TextStyle(color: muted, fontSize: 12)),
              ])),
            ],
            const SizedBox(height: 12),
            Panel(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              const Text('Contact', style: TextStyle(fontWeight: FontWeight.w700)),
              const SizedBox(height: 8),
              if (c['email'] != null) _row(Icons.mail_outline, '${c['email']}', () => _open(context, Uri(scheme: 'mailto', path: '${c['email']}'))),
              if (c['phone'] != null) _row(Icons.call_outlined, '${c['phone']}', () => _open(context, Uri(scheme: 'tel', path: '${c['phone']}'))),
              if (c['phone'] != null) _row(Icons.chat_outlined, 'WhatsApp', () => _open(context, Uri.parse('https://wa.me/${'${c['phone']}'.replaceAll(RegExp(r'[^0-9]'), '')}'))),
              if (safeWebUri(c['profile_url'] as String?) case final u?) _row(Icons.open_in_new, 'Open profile', () => _open(context, u)),
              const SizedBox(height: 8),
              Text(c['consent'] == true ? 'Agreed to data use${parseTime(c['consent_at']) != null ? ' on ${dayOf(parseTime(c['consent_at'])!)}' : ''}' : 'No consent on record', style: const TextStyle(color: muted, fontSize: 12)),
            ])),
          ]);
        },
      ),
    );
  }

  Widget _row(IconData icon, String text, VoidCallback onTap) => InkWell(
        onTap: onTap,
        child: Padding(padding: const EdgeInsets.symmetric(vertical: 8), child: Row(children: [Icon(icon, size: 20, color: brand), const SizedBox(width: 10), Expanded(child: Text(text))])),
      );

  Future<void> _move(BuildContext context, Map app, Future<void> Function() reload) async {
    final picked = await showModalBottomSheet<String>(
      context: context,
      builder: (_) => SafeArea(child: ListView(shrinkWrap: true, children: [
        const Padding(padding: EdgeInsets.all(16), child: Text('Move to', style: TextStyle(fontWeight: FontWeight.w700))),
        for (final s in session.stages) ListTile(title: Text(s), trailing: s == app['stage'] ? const Icon(Icons.check) : null, onTap: () => Navigator.pop(context, s)),
      ])),
    );
    if (picked == null || picked == app['stage']) return;
    try {
      await Api.instance.put('/applications/${app['id']}/stage', {'stage': picked});
      if (context.mounted) toast(context, 'Moved to $picked');
      await reload();
    } catch (e) {
      if (context.mounted) toast(context, '$e', error: true);
    }
  }
}
