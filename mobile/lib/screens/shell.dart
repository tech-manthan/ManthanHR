import 'approvals.dart';
import 'package:material_ui/material_ui.dart';

import '../session.dart';
import 'candidates.dart';
import 'home.dart';
import 'pipeline.dart';
import 'schedule.dart';

/// The four tabs from the mobile design. A tab hides when the company's
/// feature flag for it is off.
class Shell extends StatefulWidget {
  const Shell({super.key, required this.session});
  final Session session;
  @override
  State<Shell> createState() => _ShellState();
}

class _ShellState extends State<Shell> {
  int _i = 0;

  @override
  Widget build(BuildContext context) {
    final s = widget.session;
    final tabs = <(IconData, String, Widget)>[
      (Icons.home_outlined, 'Home', HomeScreen(session: s, openTab: (name) => setState(() => _i = _index(name)))),
      (Icons.people_outline, 'Candidates', CandidatesScreen(session: s)),
      if (s.on('pipeline.board')) (Icons.view_kanban_outlined, 'Pipeline', PipelineScreen(session: s)),
      if (s.on('interviews.scheduling')) (Icons.calendar_today_outlined, 'Schedule', ScheduleScreen(session: s)),
      if (_canApprove(s)) (Icons.task_alt_outlined, 'Approvals', const ApprovalsScreen()),
    ];
    if (_i >= tabs.length) _i = 0;
    return Scaffold(
      body: IndexedStack(index: _i, children: [for (final t in tabs) t.$3]),
      bottomNavigationBar: NavigationBar(
        selectedIndex: _i,
        onDestinationSelected: (v) => setState(() => _i = v),
        destinations: [for (final t in tabs) NavigationDestination(icon: Icon(t.$1), label: t.$2)],
      ),
    );
  }

  int _index(String name) {
    final names = ['Home', 'Candidates', if (widget.session.on('pipeline.board')) 'Pipeline', if (widget.session.on('interviews.scheduling')) 'Schedule', if (_canApprove(widget.session)) 'Approvals'];
    final i = names.indexOf(name);
    return i < 0 ? 0 : i;
  }
}

/// Viewers can't approve; everyone from interviewer up can be asked to.
bool _canApprove(Session s) => '${(s.boot?['user'] as Map?)?['role'] ?? 'viewer'}' != 'viewer';

/// Loads something from the server and shows a spinner, an error with a
/// retry, or the result. Pull down to reload.
class Loader<T> extends StatefulWidget {
  const Loader({super.key, required this.load, required this.builder});
  final Future<T> Function() load;
  final Widget Function(BuildContext, T, Future<void> Function()) builder;
  @override
  State<Loader<T>> createState() => LoaderState<T>();
}

class LoaderState<T> extends State<Loader<T>> {
  T? _data;
  String? _err;
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    reload();
  }

  Future<void> reload() async {
    setState(() { _loading = true; });
    try {
      final d = await widget.load();
      if (mounted) setState(() { _data = d; _err = null; });
    } catch (e) {
      if (mounted) setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    if (_data == null && _loading) return const Center(child: CircularProgressIndicator());
    if (_data == null) {
      return Center(child: Column(mainAxisSize: MainAxisSize.min, children: [
        Padding(padding: const EdgeInsets.all(16), child: Text(_err ?? 'Something went wrong.', textAlign: TextAlign.center, style: const TextStyle(color: Color(0xFFB42318)))),
        TextButton(onPressed: reload, child: const Text('Try again')),
      ]));
    }
    return RefreshIndicator(onRefresh: reload, child: widget.builder(context, _data as T, reload));
  }
}
