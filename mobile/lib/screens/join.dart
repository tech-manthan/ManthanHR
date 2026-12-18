import 'package:material_ui/material_ui.dart';
import 'package:livekit_client/livekit_client.dart';

import '../api.dart';
import '../util.dart';

/// MJoin: joins a video interview through the company's LiveKit server.
/// If the interview is recorded or transcribed and you haven't answered yet,
/// the server asks first (428) and this screen shows that question.
class JoinScreen extends StatefulWidget {
  const JoinScreen({super.key, required this.interviewId});
  final String interviewId;
  @override
  State<JoinScreen> createState() => _JoinScreenState();
}

class _JoinScreenState extends State<JoinScreen> {
  Room? _room;
  String? _status = 'Connecting…';
  String? _err;
  bool _mic = true;
  bool _cam = true;
  bool _front = true;

  @override
  void initState() {
    super.initState();
    _join();
  }

  Future<void> _join() async {
    setState(() { _err = null; _status = 'Connecting…'; });
    Map info;
    try {
      info = await Api.instance.post('/interviews/${widget.interviewId}/join') as Map;
    } on ApiError catch (e) {
      if (e.status == 428 && e.code == 'consent_needed') {
        final agree = await _askConsent();
        if (agree == null) { if (mounted) Navigator.pop(context); return; }
        try {
          await Api.instance.post('/interviews/${widget.interviewId}/consent', {'agree': agree});
        } catch (e2) {
          setState(() { _err = '$e2'; _status = null; });
          return;
        }
        return _join();
      }
      setState(() {
        _err = e.status == 503 ? "Video calls aren't set up on this server yet. Ask your admin to connect LiveKit." : e.message;
        _status = null;
      });
      return;
    }
    final room = Room(roomOptions: const RoomOptions(adaptiveStream: true, dynacast: true));
    room.addListener(_changed);
    try {
      await room.connect('${info['url']}', '${info['token']}');
      await room.localParticipant?.setMicrophoneEnabled(true);
      await room.localParticipant?.setCameraEnabled(true);
      setState(() { _room = room; _status = null; });
    } catch (e) {
      room.removeListener(_changed);
      await room.dispose();
      setState(() { _err = "Couldn't join the call: $e"; _status = null; });
    }
  }

  void _changed() { if (mounted) setState(() {}); }

  Future<bool?> _askConsent() async {
    Map? iv;
    try { iv = (await Api.instance.get('/interviews/${widget.interviewId}') as Map)['interview'] as Map?; } catch (_) {}
    final rec = iv?['record'] == true;
    final tr = iv?['transcribe'] == true;
    final what = rec && tr ? 'recorded and transcribed' : rec ? 'recorded' : 'transcribed';
    if (!mounted) return null;
    return showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (context) => AlertDialog(
        title: const Text('Before you join'),
        content: Text('This interview is set to be $what, and an AI note-taker may join and say so. Do you agree? If anyone says no, nothing is $what.'),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context), child: const Text('Cancel')),
          TextButton(onPressed: () => Navigator.pop(context, false), child: const Text('No, join without it')),
          FilledButton(onPressed: () => Navigator.pop(context, true), child: const Text('I agree')),
        ],
      ),
    );
  }

  Future<void> _leave() async {
    final r = _room;
    _room = null;
    if (r != null) {
      r.removeListener(_changed);
      await r.disconnect();
      await r.dispose();
    }
    if (mounted) Navigator.pop(context);
  }

  @override
  void dispose() {
    final r = _room;
    if (r != null) {
      r.removeListener(_changed);
      r.disconnect();
      r.dispose();
    }
    super.dispose();
  }

  VideoTrack? _videoOf(Participant p) {
    for (final pub in p.videoTrackPublications) {
      final t = pub.track;
      if (t is VideoTrack && !pub.muted) return t;
    }
    return null;
  }

  Widget _tile(Participant p, {bool mirror = false}) {
    final t = _videoOf(p);
    return ClipRRect(
      borderRadius: BorderRadius.circular(12),
      child: Container(
        color: const Color(0xFF1D2939),
        child: Stack(fit: StackFit.expand, children: [
          if (t != null)
            VideoTrackRenderer(t, mirrorMode: mirror ? VideoViewMirrorMode.mirror : VideoViewMirrorMode.off)
          else
            Center(child: Avatar(p.name.isEmpty ? p.identity : p.name, size: 64)),
          Positioned(
            left: 8, bottom: 8,
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
              decoration: BoxDecoration(color: Colors.black54, borderRadius: BorderRadius.circular(6)),
              child: Text(p.name.isEmpty ? p.identity : p.name, style: const TextStyle(color: Colors.white, fontSize: 12)),
            ),
          ),
        ]),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final room = _room;
    if (room == null) {
      return Scaffold(
        backgroundColor: side,
        appBar: AppBar(backgroundColor: side, foregroundColor: Colors.white, title: const Text('Interview')),
        body: Center(
          child: _err != null
              ? Column(mainAxisSize: MainAxisSize.min, children: [
                  Padding(padding: const EdgeInsets.all(24), child: Text(_err!, textAlign: TextAlign.center, style: const TextStyle(color: Colors.white))),
                  FilledButton(onPressed: _join, child: const Text('Try again')),
                ])
              : Column(mainAxisSize: MainAxisSize.min, children: [
                  const CircularProgressIndicator(),
                  const SizedBox(height: 12),
                  Text(_status ?? '', style: const TextStyle(color: Colors.white70)),
                ]),
        ),
      );
    }
    final remotes = room.remoteParticipants.values.toList();
    final me = room.localParticipant;
    return Scaffold(
      backgroundColor: side,
      body: SafeArea(
        child: Column(children: [
          Expanded(
            child: Padding(
              padding: const EdgeInsets.all(8),
              child: remotes.isEmpty
                  ? const Center(child: Text('Waiting for others to join…', style: TextStyle(color: Colors.white70)))
                  : GridView.count(
                      crossAxisCount: remotes.length > 1 ? 2 : 1,
                      mainAxisSpacing: 8, crossAxisSpacing: 8,
                      childAspectRatio: remotes.length > 1 ? 0.8 : 0.6,
                      children: [for (final p in remotes) _tile(p)],
                    ),
            ),
          ),
          if (me != null) SizedBox(height: 150, child: Padding(padding: const EdgeInsets.symmetric(horizontal: 8), child: Align(alignment: Alignment.centerRight, child: AspectRatio(aspectRatio: 0.75, child: _tile(me, mirror: _front))))),
          Padding(
            padding: const EdgeInsets.all(16),
            child: Row(mainAxisAlignment: MainAxisAlignment.spaceEvenly, children: [
              _btn(_mic ? Icons.mic : Icons.mic_off, _mic ? 'Mute' : 'Unmute', () async { _mic = !_mic; await me?.setMicrophoneEnabled(_mic); setState(() {}); }),
              _btn(_cam ? Icons.videocam : Icons.videocam_off, _cam ? 'Camera off' : 'Camera on', () async { _cam = !_cam; await me?.setCameraEnabled(_cam); setState(() {}); }),
              _btn(Icons.cameraswitch_outlined, 'Flip camera', () async {
                final pub = me?.videoTrackPublications.firstOrNull;
                final track = pub?.track;
                if (track is LocalVideoTrack) {
                  _front = !_front;
                  try { await track.setCameraPosition(_front ? CameraPosition.front : CameraPosition.back); } catch (_) {}
                  setState(() {});
                }
              }),
              _btn(Icons.call_end, 'Leave', _leave, danger: true),
            ]),
          ),
        ]),
      ),
    );
  }

  Widget _btn(IconData icon, String label, VoidCallback onTap, {bool danger = false}) => Column(mainAxisSize: MainAxisSize.min, children: [
        IconButton.filled(
          style: IconButton.styleFrom(backgroundColor: danger ? const Color(0xFFD92D20) : Colors.white24, foregroundColor: Colors.white),
          onPressed: onTap,
          icon: Icon(icon),
          tooltip: label,
        ),
        Text(label, style: const TextStyle(color: Colors.white70, fontSize: 11)),
      ]);
}
