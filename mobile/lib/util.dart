import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';

const brand = Color(0xFF4F46E5);
const ink = Color(0xFF101828);
const muted = Color(0xFF667085);
const line = Color(0xFFE4E7EC);
const page = Color(0xFFF8FAFC);
const side = Color(0xFF0F1629);

String initials(String? name) {
  final parts = (name ?? '').trim().split(RegExp(r'\s+')).where((p) => p.isNotEmpty).toList();
  if (parts.isEmpty) return '?';
  final first = parts.first[0];
  final last = parts.length > 1 ? parts.last[0] : '';
  return (first + last).toUpperCase();
}

/// Green from 75, amber from 50, red below, as on the web.
Color scoreColor(num score) => score >= 75
    ? const Color(0xFF067647)
    : score >= 50
        ? const Color(0xFFB54708)
        : const Color(0xFFB42318);

Color scoreBg(num score) => score >= 75
    ? const Color(0xFFECFDF3)
    : score >= 50
        ? const Color(0xFFFFFAEB)
        : const Color(0xFFFEF3F2);

DateTime? parseTime(dynamic v) => v is String ? DateTime.tryParse(v)?.toLocal() : null;

String timeOf(DateTime d) => DateFormat.jm().format(d);
String dayOf(DateTime d) => DateFormat.MMMd().format(d);
String dateTimeOf(DateTime d) => DateFormat.MMMd().add_jm().format(d);

bool sameDay(DateTime a, DateTime b) => a.year == b.year && a.month == b.month && a.day == b.day;

/// "Starts in 12 minutes", "Started 5 minutes ago" or the time.
String startsIn(DateTime start, DateTime now) {
  final m = start.difference(now).inMinutes;
  if (m > 0 && m < 60) return 'Starts in $m ${m == 1 ? 'minute' : 'minutes'}';
  if (m <= 0 && m > -120) return m == 0 ? 'Starting now' : 'Started ${-m} min ago';
  return '${sameDay(start, now) ? 'Today' : dayOf(start)} at ${timeOf(start)}';
}

String greeting(DateTime now) => now.hour < 12 ? 'Good morning' : now.hour < 17 ? 'Good afternoon' : 'Good evening';

class Avatar extends StatelessWidget {
  const Avatar(this.name, {super.key, this.size = 40});
  final String? name;
  final double size;
  @override
  Widget build(BuildContext context) => CircleAvatar(
        radius: size / 2,
        backgroundColor: const Color(0xFFEEF2FF),
        child: Text(initials(name), style: TextStyle(color: const Color(0xFF4338CA), fontWeight: FontWeight.w600, fontSize: size * 0.36)),
      );
}

class ScoreChip extends StatelessWidget {
  const ScoreChip(this.score, {super.key, this.big = false});
  final num score;
  final bool big;
  @override
  Widget build(BuildContext context) => Container(
        padding: EdgeInsets.symmetric(horizontal: big ? 12 : 8, vertical: big ? 6 : 3),
        decoration: BoxDecoration(color: scoreBg(score), borderRadius: BorderRadius.circular(8)),
        child: Text('${score.round()}', style: TextStyle(color: scoreColor(score), fontWeight: FontWeight.w700, fontSize: big ? 20 : 13)),
      );
}

class Panel extends StatelessWidget {
  const Panel({super.key, required this.child, this.padding = const EdgeInsets.all(16)});
  final Widget child;
  final EdgeInsets padding;
  @override
  Widget build(BuildContext context) => Container(
        padding: padding,
        decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(12), border: Border.all(color: line)),
        child: child,
      );
}

class ErrorText extends StatelessWidget {
  const ErrorText(this.message, {super.key, this.retry});
  final String message;
  final VoidCallback? retry;
  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.all(16),
        child: Column(mainAxisSize: MainAxisSize.min, children: [
          Text(message, textAlign: TextAlign.center, style: const TextStyle(color: Color(0xFFB42318))),
          if (retry != null) TextButton(onPressed: retry, child: const Text('Try again')),
        ]),
      );
}

void toast(BuildContext context, String msg, {bool error = false}) {
  ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(msg), backgroundColor: error ? const Color(0xFFB42318) : null));
}

/// A candidate's link, only if it is a plain web link (http or https).
/// Links come from resumes and forms, so anything else is not opened.
Uri? safeWebUri(String? raw) {
  if (raw == null) return null;
  final t = raw.trim();
  if (t.isEmpty || t.length > 2000 || RegExp(r'[\s"<>`\\]').hasMatch(t)) return null;
  final u = Uri.tryParse(t);
  if (u == null || (u.scheme != 'https' && u.scheme != 'http') || u.host.isEmpty) return null;
  return u;
}

/// Plain http sends the sign-in token unprotected, so it is only allowed for
/// this phone, a private network or a .local name. Everything else needs https.
bool plainHttpAllowed(String host) {
  final h = host.toLowerCase();
  if (h == 'localhost' || h.endsWith('.local') || h == '::1' || h == '[::1]') return true;
  final p = h.split('.').map(int.tryParse).toList();
  if (p.length != 4 || p.any((x) => x == null || x < 0 || x > 255)) return false;
  final a = p[0]!, b = p[1]!;
  return a == 10 || a == 127 || (a == 192 && b == 168) || (a == 172 && b >= 16 && b <= 31) || (a == 100 && b >= 64 && b <= 127);
}
