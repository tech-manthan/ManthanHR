import 'package:material_ui/material_ui.dart';

import '../api.dart';
import '../session.dart';
import '../util.dart';
import 'join.dart';
import 'recordings.dart';

const modeLabel = {'video': 'Video call', 'phone': 'Phone', 'in_person': 'In person'};

/// MSchedule: a week strip, the day's interviews and a Join button for video
/// calls from 15 minutes before they start.
class ScheduleScreen extends StatefulWidget {
  const ScheduleScreen({super.key, required this.session});
  final Session session;
  @override
  State<ScheduleScreen> createState() => _ScheduleScreenState();
}

class _ScheduleScreenState extends State<ScheduleScreen> {
  late DateTime _weekStart;
  late DateTime _day;
  List<Map> _list = [];
  bool _loading = true;
  String? _err;

  @override
  void initState() {
    super.initState();
    final now = DateTime.now();
    _day = DateTime(now.year, now.month, now.day);
    _weekStart = _day.subtract(Duration(days: _day.weekday - 1));
    _load();
  }

  Future<void> _load() async {
    setState(() { _loading = true; _err = null; });
    try {
      final from = _weekStart.toUtc().toIso8601String();
      final to = _weekStart.add(const Duration(days: 7)).toUtc().toIso8601String();
      final l = (await Api.instance.get('/interviews?from=${Uri.encodeComponent(from)}&to=${Uri.encodeComponent(to)}') as List).cast<Map>();
      l.sort((a, b) => '${a['starts_at']}'.compareTo('${b['starts_at']}'));
      if (mounted) setState(() => _list = l);
    } catch (e) {
      if (mounted) setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  void _shift(int weeks) {
    setState(() {
      _weekStart = _weekStart.add(Duration(days: 7 * weeks));
      _day = _weekStart;
    });
    _load();
  }

  @override
  Widget build(BuildContext context) {
    final days = [for (var i = 0; i < 7; i++) _weekStart.add(Duration(days: i))];
    final items = _list.where((i) { final t = parseTime(i['starts_at']); return t != null && sameDay(t, _day); }).toList();
    return Scaffold(
      appBar: AppBar(title: const Text('Schedule'), actions: [
        IconButton(tooltip: 'Last week', icon: const Icon(Icons.chevron_left), onPressed: () => _shift(-1)),
        IconButton(tooltip: 'Next week', icon: const Icon(Icons.chevron_right), onPressed: () => _shift(1)),
      ]),
      body: Column(children: [
        SizedBox(
          height: 72,
          child: Row(children: [
            for (final d in days)
              Expanded(
                child: InkWell(
                  onTap: () => setState(() => _day = d),
                  child: Container(
                    margin: const EdgeInsets.all(4),
                    decoration: BoxDecoration(color: sameDay(d, _day) ? brand : Colors.white, borderRadius: BorderRadius.circular(10), border: Border.all(color: line)),
                    child: Column(mainAxisAlignment: MainAxisAlignment.center, children: [
                      Text(['M', 'T', 'W', 'T', 'F', 'S', 'S'][d.weekday - 1], style: TextStyle(fontSize: 11, color: sameDay(d, _day) ? Colors.white70 : muted)),
                      Text('${d.day}', style: TextStyle(fontWeight: FontWeight.w700, color: sameDay(d, _day) ? Colors.white : ink)),
                      if (_list.any((i) { final t = parseTime(i['starts_at']); return t != null && sameDay(t, d); }))
                        Container(width: 5, height: 5, margin: const EdgeInsets.only(top: 3), decoration: BoxDecoration(shape: BoxShape.circle, color: sameDay(d, _day) ? Colors.white : brand)),
                    ]),
                  ),
                ),
              ),
          ]),
        ),
        Expanded(
          child: _loading && _list.isEmpty
              ? const Center(child: CircularProgressIndicator())
              : _err != null
                  ? Center(child: ErrorText(_err!, retry: _load))
                  : RefreshIndicator(
                      onRefresh: _load,
                      child: ListView(padding: const EdgeInsets.all(16), children: [
                        if (items.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('No interviews this day.', textAlign: TextAlign.center, style: TextStyle(color: muted))),
                        for (final i in items) _InterviewCard(i: i),
                      ]),
                    ),
        ),
      ]),
    );
  }
}

class _InterviewCard extends StatelessWidget {
  const _InterviewCard({required this.i});
  final Map i;
  @override
  Widget build(BuildContext context) {
    final start = parseTime(i['starts_at'])!;
    final video = i['mode'] == 'video';
    final canJoin = video && i['status'] == 'scheduled' && start.difference(DateTime.now()).inMinutes <= 15 && DateTime.now().isBefore(start.add(Duration(minutes: (i['duration_min'] as num? ?? 60).toInt() + 30)));
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Panel(
        child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
          Text('${timeOf(start)} · ${i['duration_min']} min', style: const TextStyle(color: muted, fontSize: 13)),
          const SizedBox(height: 2),
          Text('${i['title']}', style: const TextStyle(fontWeight: FontWeight.w600)),
          Text([modeLabel[i['mode']] ?? '${i['mode']}', if (i['agent_profile_id'] != null) 'AI notes', if (i['status'] != 'scheduled') '${i['status']}'].join(' · '), style: const TextStyle(color: muted, fontSize: 13)),
          if (!video && '${i['location'] ?? ''}'.isNotEmpty) Text('${i['location']}', style: const TextStyle(fontSize: 13)),
          if (i['record'] == true)
            TextButton.icon(
              onPressed: () => Navigator.push(context, MaterialPageRoute(builder: (_) => RecordingsScreen(interviewId: '${i['id']}', title: '${i['title']}'))),
              icon: const Icon(Icons.play_circle_outline),
              label: const Text('Recordings'),
            ),
          if (video) ...[
            const SizedBox(height: 8),
            FilledButton.icon(
              onPressed: canJoin ? () => Navigator.push(context, MaterialPageRoute(builder: (_) => JoinScreen(interviewId: '${i['id']}'))) : null,
              icon: const Icon(Icons.videocam_outlined),
              label: Text(canJoin ? 'Join call' : 'Opens 15 minutes before'),
            ),
          ],
        ]),
      ),
    );
  }
}

/// Book an interview for one applicant. The server sends nothing by itself;
/// it gives back join links that you share with people yourself.
class NewInterviewScreen extends StatefulWidget {
  const NewInterviewScreen({super.key, required this.session, required this.applicationId, required this.name});
  final Session session;
  final String applicationId;
  final String name;
  @override
  State<NewInterviewScreen> createState() => _NewInterviewScreenState();
}

class _NewInterviewScreenState extends State<NewInterviewScreen> {
  late DateTime _start;
  int _minutes = 45;
  late String _mode;
  final _title = TextEditingController();
  final _location = TextEditingController();
  bool _busy = false;
  String? _err;
  List<Map>? _invites;

  @override
  void initState() {
    super.initState();
    final now = DateTime.now().add(const Duration(days: 1));
    _start = DateTime(now.year, now.month, now.day, 10);
    _mode = widget.session.on('interviews.live') ? 'video' : 'phone';
    _title.text = 'Interview with ${widget.name}';
  }

  Future<void> _pickDate() async {
    final d = await showDatePicker(context: context, initialDate: _start, firstDate: DateTime.now().subtract(const Duration(days: 1)), lastDate: DateTime.now().add(const Duration(days: 365)));
    if (d == null || !mounted) return;
    final t = await showTimePicker(context: context, initialTime: TimeOfDay.fromDateTime(_start));
    if (t == null) return;
    setState(() => _start = DateTime(d.year, d.month, d.day, t.hour, t.minute));
  }

  Future<void> _book() async {
    setState(() { _busy = true; _err = null; });
    try {
      final r = await Api.instance.post('/interviews', {
        'application_id': widget.applicationId,
        'title': _title.text.trim(),
        'starts_at': _start.toUtc().toIso8601String(),
        'duration_min': _minutes,
        'mode': _mode,
        'location': _mode == 'video' ? '' : _location.text.trim(),
        'record': false,
        'transcribe': false,
        'agent_profile_id': null,
        'scorecard_template_id': null,
        'interviewers': [widget.session.user['id']],
        'observers': [],
      }) as Map;
      setState(() => _invites = ((r['invites'] as List?) ?? []).cast<Map>());
    } catch (e) {
      setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final liveOn = widget.session.on('interviews.live');
    if (_invites != null) {
      return Scaffold(
        appBar: AppBar(title: const Text('Interview booked')),
        body: ListView(padding: const EdgeInsets.all(16), children: [
          Text('Booked for ${dateTimeOf(_start)}. Nothing has been sent to anyone.', style: const TextStyle(fontWeight: FontWeight.w600)),
          const SizedBox(height: 8),
          const Text('Share each person\'s own join link with them yourself, by mail or message.', style: TextStyle(color: muted)),
          const SizedBox(height: 12),
          for (final inv in _invites!)
            Panel(child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
              Text('${inv['name']} (${inv['role']})', style: const TextStyle(fontWeight: FontWeight.w600)),
              SelectableText('${inv['link']}', style: const TextStyle(fontSize: 12)),
            ])),
          const SizedBox(height: 16),
          FilledButton(onPressed: () => Navigator.pop(context), child: const Text('Done')),
        ]),
      );
    }
    return Scaffold(
      appBar: AppBar(title: const Text('Schedule interview')),
      body: ListView(padding: const EdgeInsets.all(16), children: [
        TextField(controller: _title, decoration: const InputDecoration(labelText: 'Title', border: OutlineInputBorder())),
        const SizedBox(height: 12),
        ListTile(
          contentPadding: EdgeInsets.zero,
          title: const Text('Date and time'),
          subtitle: Text(dateTimeOf(_start)),
          trailing: const Icon(Icons.edit_calendar_outlined),
          onTap: _pickDate,
        ),
        DropdownButtonFormField<int>(
          initialValue: _minutes,
          decoration: const InputDecoration(labelText: 'Length', border: OutlineInputBorder()),
          items: [for (final m in [15, 30, 45, 60, 90]) DropdownMenuItem(value: m, child: Text('$m minutes'))],
          onChanged: (v) => setState(() => _minutes = v ?? 45),
        ),
        const SizedBox(height: 12),
        SegmentedButton<String>(
          segments: [
            if (liveOn) const ButtonSegment(value: 'video', label: Text('Video')),
            const ButtonSegment(value: 'phone', label: Text('Phone')),
            const ButtonSegment(value: 'in_person', label: Text('In person')),
          ],
          selected: {_mode},
          onSelectionChanged: (v) => setState(() => _mode = v.first),
        ),
        if (_mode != 'video') ...[
          const SizedBox(height: 12),
          TextField(controller: _location, decoration: InputDecoration(labelText: _mode == 'phone' ? 'Phone number or note' : 'Address', border: const OutlineInputBorder())),
        ],
        const SizedBox(height: 8),
        const Text('You are the interviewer. Add others, AI notes and scorecards from the web or desktop app.', style: TextStyle(color: muted, fontSize: 12)),
        if (_err != null) Padding(padding: const EdgeInsets.only(top: 12), child: Text(_err!, style: const TextStyle(color: Color(0xFFB42318)))),
        const SizedBox(height: 16),
        FilledButton(onPressed: _busy || _title.text.trim().isEmpty ? null : _book, child: Text(_busy ? 'Booking…' : 'Book interview')),
      ]),
    );
  }
}
