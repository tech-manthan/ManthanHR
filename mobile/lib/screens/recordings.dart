import 'package:material_ui/material_ui.dart';
import 'package:video_player/video_player.dart';

import '../api.dart';
import '../util.dart';

/// The full address of a playback link the server gave (it may start with /).
String playbackUrl(String server, String url) =>
    url.startsWith('/') ? '${server.replaceAll(RegExp(r'/+$'), '')}$url' : url;

/// The sound-only stream next to a master playlist link.
String audioOnlyUrl(String url) => url.replaceFirst(RegExp(r'master\.m3u8$'), 'audio/index.m3u8');

String durationText(num secs) {
  final t = secs.round();
  final h = t ~/ 3600, m = (t % 3600) ~/ 60, s = t % 60;
  String p(int n) => n.toString().padLeft(2, '0');
  return h > 0 ? '$h:${p(m)}:${p(s)}' : '$m:${p(s)}';
}

String recordingStatus(Map r) {
  switch (r['status']) {
    case 'recording': return 'Recording now';
    case 'waiting':
    case 'processing': return 'Preparing for playback';
    case 'ready': return r['duration_s'] is num ? durationText(r['duration_s'] as num) : 'Ready';
    default: return 'Could not be prepared';
  }
}

/// An interview's recordings. Playing one streams it in the quality that
/// suits the connection (360p to 1080p, or sound only).
class RecordingsScreen extends StatefulWidget {
  const RecordingsScreen({super.key, required this.interviewId, required this.title});
  final String interviewId;
  final String title;
  @override
  State<RecordingsScreen> createState() => _RecordingsScreenState();
}

class _RecordingsScreenState extends State<RecordingsScreen> {
  List<Map> _list = [];
  bool _loading = true;
  String? _err;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    setState(() { _loading = true; _err = null; });
    try {
      final l = (await Api.instance.get('/interviews/${widget.interviewId}/recordings') as List).cast<Map>();
      if (mounted) setState(() => _list = l);
    } catch (e) {
      if (mounted) setState(() => _err = '$e');
    } finally {
      if (mounted) setState(() => _loading = false);
    }
  }

  Future<void> _play(Map r, {bool audio = false}) async {
    try {
      final link = await Api.instance.get('/recordings/${r['id']}/play') as Map;
      var url = playbackUrl(Api.instance.server ?? '', '${link['url']}');
      if (audio) url = audioOnlyUrl(url);
      if (!mounted) return;
      Navigator.push(context, MaterialPageRoute(builder: (_) => PlayerScreen(url: url, title: widget.title, audioOnly: audio)));
    } catch (e) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text('$e')));
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(title: const Text('Recordings')),
      body: _loading && _list.isEmpty
          ? const Center(child: CircularProgressIndicator())
          : _err != null
              ? Center(child: ErrorText(_err!, retry: _load))
              : RefreshIndicator(
                  onRefresh: _load,
                  child: ListView(padding: const EdgeInsets.all(16), children: [
                    if (_list.isEmpty) const Padding(padding: EdgeInsets.all(24), child: Text('No recordings yet.', textAlign: TextAlign.center, style: TextStyle(color: muted))),
                    for (final r in _list)
                      Padding(
                        padding: const EdgeInsets.only(bottom: 8),
                        child: Panel(
                          child: Column(crossAxisAlignment: CrossAxisAlignment.start, children: [
                            Text(r['source'] == 'livekit' ? 'Call recording' : 'Uploaded recording', style: const TextStyle(fontWeight: FontWeight.w600)),
                            Text(recordingStatus(r), style: const TextStyle(color: muted, fontSize: 13)),
                            if (r['status'] == 'failed' && r['error'] != null) Text('${r['error']}', style: const TextStyle(color: Colors.red, fontSize: 13)),
                            if (r['status'] == 'ready') ...[
                              const SizedBox(height: 8),
                              Row(children: [
                                FilledButton.icon(onPressed: () => _play(r), icon: const Icon(Icons.play_arrow), label: const Text('Play')),
                                const SizedBox(width: 8),
                                if ((r['qualities'] as List? ?? []).contains('audio'))
                                  OutlinedButton.icon(onPressed: () => _play(r, audio: true), icon: const Icon(Icons.headphones), label: const Text('Sound only')),
                              ]),
                            ],
                          ]),
                        ),
                      ),
                  ]),
                ),
    );
  }
}

/// Plays an HLS stream (ExoPlayer on Android, AVPlayer on iPhone).
class PlayerScreen extends StatefulWidget {
  const PlayerScreen({super.key, required this.url, required this.title, this.audioOnly = false});
  final String url;
  final String title;
  final bool audioOnly;
  @override
  State<PlayerScreen> createState() => _PlayerScreenState();
}

class _PlayerScreenState extends State<PlayerScreen> {
  late final VideoPlayerController _c;
  String? _err;

  @override
  void initState() {
    super.initState();
    _c = VideoPlayerController.networkUrl(Uri.parse(widget.url), formatHint: VideoFormat.hls);
    _c.initialize().then((_) {
      if (mounted) { setState(() {}); _c.play(); }
    }).catchError((Object e) {
      if (mounted) setState(() => _err = 'The recording could not be loaded. Go back and press Play again.');
    });
    _c.addListener(() { if (mounted) setState(() {}); });
  }

  @override
  void dispose() {
    _c.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final v = _c.value;
    return Scaffold(
      appBar: AppBar(title: Text(widget.title)),
      body: Center(
        child: _err != null
            ? Padding(padding: const EdgeInsets.all(24), child: Text(_err!, textAlign: TextAlign.center))
            : !v.isInitialized
                ? const CircularProgressIndicator()
                : Column(mainAxisSize: MainAxisSize.min, children: [
                    if (!widget.audioOnly) AspectRatio(aspectRatio: v.aspectRatio, child: VideoPlayer(_c))
                    else const Icon(Icons.headphones, size: 96, color: muted),
                    VideoProgressIndicator(_c, allowScrubbing: true, padding: const EdgeInsets.all(12)),
                    Row(mainAxisAlignment: MainAxisAlignment.center, children: [
                      IconButton(
                        iconSize: 40,
                        tooltip: v.isPlaying ? 'Pause' : 'Play',
                        icon: Icon(v.isPlaying ? Icons.pause_circle : Icons.play_circle),
                        onPressed: () => v.isPlaying ? _c.pause() : _c.play(),
                      ),
                      Text('${durationText(v.position.inSeconds)} / ${durationText(v.duration.inSeconds)}', style: const TextStyle(color: muted)),
                    ]),
                  ]),
      ),
    );
  }
}
