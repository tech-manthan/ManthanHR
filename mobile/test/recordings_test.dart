import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:manthanhr/api.dart';
import 'package:manthanhr/screens/recordings.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  test('playback links are made whole and sound-only is next to them', () {
    expect(playbackUrl('https://hr.example.com/', '/api/v1/media/abc/master.m3u8'), 'https://hr.example.com/api/v1/media/abc/master.m3u8');
    expect(playbackUrl('https://hr.example.com', 'https://cdn.example.com/api/v1/media/abc/master.m3u8'), 'https://cdn.example.com/api/v1/media/abc/master.m3u8');
    expect(audioOnlyUrl('https://x/api/v1/media/abc/master.m3u8'), 'https://x/api/v1/media/abc/audio/index.m3u8');
  });

  test('statuses read plainly', () {
    expect(durationText(75.4), '1:15');
    expect(durationText(3723), '1:02:03');
    expect(recordingStatus({'status': 'ready', 'duration_s': 754}), '12:34');
    expect(recordingStatus({'status': 'processing'}), 'Preparing for playback');
    expect(recordingStatus({'status': 'failed'}), 'Could not be prepared');
  });

  testWidgets('lists recordings and offers Play only for ready ones', (t) async {
    Api.instance.useForTests(server: 'https://hr.test', token: 'hrs_t');
    Api.instance.client = MockClient((req) async {
      expect(req.headers['authorization'], 'Bearer hrs_t');
      if (req.url.path == '/api/v1/interviews/iv1/recordings') {
        return http.Response(jsonEncode([
          {'id': 'r1', 'status': 'ready', 'source': 'upload', 'duration_s': 75, 'qualities': ['360p', '720p', 'audio']},
          {'id': 'r2', 'status': 'processing', 'source': 'livekit', 'qualities': []},
        ]), 200);
      }
      return http.Response('{}', 404);
    });
    await t.pumpWidget(const MaterialApp(home: RecordingsScreen(interviewId: 'iv1', title: 'First chat')));
    await t.pumpAndSettle();
    expect(find.text('Uploaded recording'), findsOneWidget);
    expect(find.text('1:15'), findsOneWidget);
    expect(find.text('Call recording'), findsOneWidget);
    expect(find.text('Preparing for playback'), findsOneWidget);
    expect(find.text('Play'), findsOneWidget);
    expect(find.text('Sound only'), findsOneWidget);
  });
}
