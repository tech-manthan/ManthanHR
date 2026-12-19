import 'dart:async';
import 'dart:io';

import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';

import 'api.dart';

/// Where the bytes of a file come from, piece by piece.
abstract class PieceSource {
  String get name;
  int get size;
  /// A stable id for "the same file", so a stopped upload can resume.
  String get identity;
  Future<List<int>> read(int start, int length);
}

class FilePieces implements PieceSource {
  FilePieces(this.file, this.name, this.size, this.modified);
  final File file;
  @override
  final String name;
  @override
  final int size;
  final DateTime modified;
  @override
  String get identity => '$name.$size.${modified.millisecondsSinceEpoch}';

  static Future<FilePieces> open(File f, String name) async =>
      FilePieces(f, name, await f.length(), await f.lastModified());

  @override
  Future<List<int>> read(int start, int length) async {
    final raf = await file.open();
    try {
      await raf.setPosition(start);
      return await raf.read(length);
    } finally {
      await raf.close();
    }
  }
}

/// Files above this size, and every ZIP, go up in pieces.
const piecesFrom = 8 * 1024 * 1024;
bool needsPieces(String name, int size) => size > piecesFrom || name.toLowerCase().endsWith('.zip');

/// Sends a large file in 8 MB pieces: straight to storage when the server
/// uses S3-style storage, or to the server itself. Each piece is retried, a
/// stopped upload picks up where it left off, and the result comes back
/// once the server has read the file in the background.
class PieceUploader {
  PieceUploader({Future<void> Function(Duration)? sleep, this.pollEvery = const Duration(seconds: 2), this.parallel = 3})
      : _sleep = sleep ?? Future.delayed;

  final Future<void> Function(Duration) _sleep;
  final Duration pollEvery;
  final int parallel;

  Future<String?> _recall(String k) async => (await SharedPreferences.getInstance()).getString(k);
  Future<void> _keep(String k, String? v) async {
    final p = await SharedPreferences.getInstance();
    if (v == null) {
      await p.remove(k);
    } else {
      await p.setString(k, v);
    }
  }

  Future<Map> upload(String jobId, PieceSource src, {void Function(int sent, int total, String stage)? onProgress}) async {
    final api = Api.instance;
    final memo = 'manthanhr.upload.$jobId.${src.identity}';
    Map? up;
    final old = await _recall(memo);
    if (old != null) {
      try {
        final s = await api.get('/uploads/$old') as Map;
        if (s['status'] == 'receiving') up = s;
      } catch (_) {/* gone: start again */}
    }
    up ??= await api.post('/uploads', {'job_id': jobId, 'filename': src.name, 'size': src.size}) as Map;
    final id = '${up['id']}';
    await _keep(memo, id);
    final parts = up['parts'] as int;
    final partSize = up['part_size'] as int;
    final received = {for (final n in (up['received'] as List? ?? [])) n as int};
    int sizeOf(int n) => n < parts ? partSize : src.size - partSize * (parts - 1);
    var sent = received.fold<int>(0, (a, n) => a + sizeOf(n));
    onProgress?.call(sent, src.size, 'sending');

    final todo = [for (var n = 1; n <= parts; n++) if (!received.contains(n)) n];
    final links = <int, Map>{};
    Future<void> fetchLinks(int from) async {
      final at = todo.indexOf(from);
      final want = todo.sublist(at, (at + 50).clamp(0, todo.length)).where((n) => n == from || !links.containsKey(n)).toList();
      final r = await api.post('/uploads/$id/links', {'parts': want}) as Map;
      for (final l in (r['parts'] as List)) {
        links[l['number'] as int] = l as Map;
      }
    }

    Future<void> sendOne(int n) async {
      for (var attempt = 0;; attempt++) {
        if (!links.containsKey(n)) await fetchLinks(n);
        final link = links[n]!;
        final bytes = await src.read((n - 1) * partSize, link['size'] as int);
        final url = '${link['url']}';
        final uri = url.startsWith('/') ? Uri.parse('${api.server}$url') : Uri.parse(url);
        final req = http.Request('PUT', uri)..bodyBytes = bytes..followRedirects = false;
        // A storage link carries its own permission; the sign-in only goes to our server.
        if (link['send_token'] == true && api.token != null) req.headers['Authorization'] = 'Bearer ${api.token}';
        var status = 0;
        try {
          final res = await api.client.send(req).timeout(const Duration(minutes: 2));
          status = res.statusCode;
          await res.stream.drain<void>();
        } catch (_) {/* dropped: try again */}
        if (status >= 200 && status < 300) {
          sent += bytes.length;
          onProgress?.call(sent, src.size, 'sending');
          return;
        }
        if (status == 401) throw ApiError(401, 'unauthorized', 'Your sign-in ended. Sign in again and add the file once more; it will carry on where it stopped.');
        if (status == 403 || status == 400) links.remove(n);
        if (attempt >= 5) throw ApiError(status, 'upload_failed', "Part of ${src.name} wouldn't go through. Check your connection and try again; it will carry on where it stopped.");
        await _sleep(Duration(milliseconds: (500 * (1 << attempt)).clamp(500, 16000)));
      }
    }

    var next = 0;
    Future<void> lane() async {
      while (next < todo.length) {
        final n = todo[next++];
        await sendOne(n);
      }
    }

    await Future.wait([for (var i = 0; i < (todo.isEmpty ? 1 : parallel.clamp(1, todo.length)); i++) lane()]);
    var s = await api.post('/uploads/$id/complete') as Map;
    await _keep(memo, null);
    onProgress?.call(src.size, src.size, 'reading');
    for (var i = 0; i < 1800 && (s['status'] == 'queued' || s['status'] == 'reading'); i++) {
      await _sleep(pollEvery);
      s = await api.get('/uploads/$id') as Map;
    }
    onProgress?.call(src.size, src.size, 'done');
    if (s['status'] == 'failed') throw ApiError(0, 'upload_failed', '${s['error'] ?? "${src.name} couldn't be read."}');
    return s;
  }
}
