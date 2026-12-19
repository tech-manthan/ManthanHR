import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:manthanhr/api.dart';
import 'package:manthanhr/upload.dart';
import 'package:shared_preferences/shared_preferences.dart';

class MemoryPieces implements PieceSource {
  MemoryPieces(this.bytes);
  final List<int> bytes;
  @override
  String get name => 'batch.zip';
  @override
  int get size => bytes.length;
  @override
  String get identity => 'batch.zip.$size';
  @override
  Future<List<int>> read(int start, int length) async => bytes.sublist(start, start + length);
}

/// A stand-in server with 8-byte pieces.
MockClient fakeServer({required bool direct, List<int> already = const [], int? dropOnce, required List<Map> sent}) {
  final state = {'id': 'u1', 'status': 'receiving', 'parts': 3, 'part_size': 8, 'size': 20, 'received': [...already]};
  var dropped = false;
  var polls = 0;
  return MockClient((req) async {
    final p = req.url.path;
    http.Response json(Object o, [int code = 200]) => http.Response(jsonEncode(o), code);
    if (req.method == 'POST' && p.endsWith('/uploads')) return json(state);
    if (req.method == 'GET' && p.endsWith('/uploads/u1')) {
      if (state['status'] != 'receiving' && ++polls > 1) { state['status'] = 'done'; state['report'] = {'added': 3}; }
      return json(state);
    }
    if (p.endsWith('/links')) {
      final nums = (jsonDecode(req.body)['parts'] as List).cast<int>();
      return json({'parts': [for (final n in nums) {'number': n, 'size': n < 3 ? 8 : 4,
        'url': direct ? 'https://storage.example.com/b/k?partNumber=$n&X-Amz-Signature=x' : '/api/v1/uploads/u1/parts/$n', 'send_token': !direct}]});
    }
    if (req.method == 'PUT') {
      final n = int.parse(req.url.queryParameters['partNumber'] ?? p.split('/').last);
      if (dropOnce == n && !dropped) { dropped = true; return http.Response('', 503); }
      sent.add({'n': n, 'auth': req.headers['Authorization'], 'size': req.bodyBytes.length, 'host': req.url.host});
      (state['received'] as List).add(n);
      return http.Response('', 200);
    }
    if (p.endsWith('/complete')) { state['status'] = 'queued'; return json(state); }
    return json({'error': 'unexpected ${req.method} $p'}, 500);
  });
}

void main() {
  setUp(() {
    SharedPreferences.setMockInitialValues({});
    Api.instance.useForTests(server: 'https://hr.example.com', token: 'hrs_test');
  });

  test('pieces go to storage without the sign-in, and the result comes back', () async {
    final sent = <Map>[];
    Api.instance.client = fakeServer(direct: true, sent: sent);
    final r = await PieceUploader(sleep: (_) async {}, pollEvery: Duration.zero).upload('job1', MemoryPieces(List.filled(20, 7)));
    expect(r['status'], 'done');
    expect(sent.map((s) => s['size']).toList()..sort(), [4, 8, 8]);
    expect(sent.every((s) => s['auth'] == null && s['host'] == 'storage.example.com'), isTrue);
  });

  test('the sign-in goes only to its own server, and a failed piece is sent again', () async {
    final sent = <Map>[];
    Api.instance.client = fakeServer(direct: false, dropOnce: 2, sent: sent);
    await PieceUploader(sleep: (_) async {}, pollEvery: Duration.zero).upload('job1', MemoryPieces(List.filled(20, 7)));
    expect(sent, hasLength(3));
    expect(sent.every((s) => s['auth'] == 'Bearer hrs_test' && s['host'] == 'hr.example.com'), isTrue);
  });

  test('a stopped upload picks up where it left off', () async {
    SharedPreferences.setMockInitialValues({'manthanhr.upload.job1.batch.zip.20': 'u1'});
    final sent = <Map>[];
    Api.instance.client = fakeServer(direct: true, already: [1, 2], sent: sent);
    await PieceUploader(sleep: (_) async {}, pollEvery: Duration.zero).upload('job1', MemoryPieces(List.filled(20, 7)));
    expect(sent.map((s) => s['n']), [3]);
  });

  test('which files go up in pieces', () {
    expect(needsPieces('a.zip', 10), isTrue);
    expect(needsPieces('a.pdf', 9 * 1024 * 1024), isTrue);
    expect(needsPieces('a.pdf', 1024), isFalse);
  });
}
