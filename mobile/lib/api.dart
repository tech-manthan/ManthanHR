import 'dart:convert';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:http/http.dart' as http;
import 'package:shared_preferences/shared_preferences.dart';

import 'util.dart';

/// An error the server or the network gave, in words people can read.
class ApiError implements Exception {
  ApiError(this.status, this.code, this.message);
  final int status;
  final String code;
  final String message;
  @override
  String toString() => message;
}

/// A small client for the ManthanHR server API (/api/v1).
/// The server address is kept in plain settings; the sign-in token is kept in
/// the phone's secure storage (Keychain on iOS, Keystore on Android).
class Api {
  Api._();
  static final Api instance = Api._();

  static const _serverKey = 'manthanhr.server';
  static const _tokenKey = 'manthanhr.token';
  final _secure = const FlutterSecureStorage();
  /// The HTTP client, swappable in tests.
  http.Client client = http.Client();

  /// For tests and the piece uploader.
  String? get token => _token;
  void useForTests({required String server, required String token}) {
    this.server = server;
    _token = token;
  }

  String? server;
  String? _token;
  void Function()? onUnauthorized;

  bool get signedIn => _token != null;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    server = prefs.getString(_serverKey);
    _token = await _secure.read(key: _tokenKey);
  }

  /// Saves the address after checking that a ManthanHR server answers there.
  Future<void> setServer(String raw) async {
    var url = raw.trim().replaceAll(RegExp(r'/+$'), '');
    if (!url.startsWith('http://') && !url.startsWith('https://')) url = 'https://$url';
    final uri = Uri.tryParse(url);
    if (uri == null || uri.host.isEmpty) throw ApiError(0, 'bad_url', "That address doesn't look right.");
    if (uri.scheme == 'http' && !plainHttpAllowed(uri.host)) {
      throw ApiError(0, 'needs_https', 'Use an https:// address. Plain http would send your sign-in unprotected.');
    }
    try {
      final check = http.Request('GET', Uri.parse('$url/api/v1/health'))..followRedirects = false;
      final r = await client.send(check).timeout(const Duration(seconds: 10));
      if (r.statusCode != 200) throw ApiError(r.statusCode, 'not_manthanhr', 'No ManthanHR server answered at that address.');
    } on ApiError {
      rethrow;
    } catch (_) {
      throw ApiError(0, 'network', "Can't reach that address. Check it and your connection.");
    }
    server = url;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_serverKey, url);
  }

  Future<void> setToken(String? t) async {
    _token = t;
    if (t == null) {
      await _secure.delete(key: _tokenKey);
    } else {
      await _secure.write(key: _tokenKey, value: t);
    }
  }

  Uri _uri(String path) => Uri.parse('$server/api/v1$path');

  Future<dynamic> request(String method, String path, {Object? body, bool auth = true}) async {
    if (server == null) throw ApiError(0, 'no_server', 'Set the server address first.');
    // Never follow a redirect: it could carry the sign-in token to another address.
    final req = http.Request(method, _uri(path))..followRedirects = false;
    if (auth && _token != null) req.headers['Authorization'] = 'Bearer $_token';
    if (body != null) {
      req.headers['Content-Type'] = 'application/json';
      req.body = jsonEncode(body);
    }
    http.Response res;
    try {
      res = await http.Response.fromStream(await client.send(req).timeout(const Duration(seconds: 30)));
    } catch (_) {
      throw ApiError(0, 'network', "Can't reach the ManthanHR server. Check your connection.");
    }
    dynamic data;
    if (res.body.isNotEmpty) {
      try {
        data = jsonDecode(utf8.decode(res.bodyBytes));
      } catch (_) {
        data = null;
      }
    }
    if (res.statusCode >= 200 && res.statusCode < 300) return data;
    final msg = (data is Map && data['error'] is String) ? data['error'] as String : 'The server answered ${res.statusCode}.';
    final code = (data is Map && data['code'] is String) ? data['code'] as String : 'error';
    if (res.statusCode == 401 && auth) {
      await setToken(null);
      onUnauthorized?.call();
    }
    throw ApiError(res.statusCode, code, msg);
  }

  Future<dynamic> get(String p) => request('GET', p);
  Future<dynamic> post(String p, [Object? b]) => request('POST', p, body: b ?? {});
  Future<dynamic> put(String p, [Object? b]) => request('PUT', p, body: b ?? {});
  Future<dynamic> patch(String p, [Object? b]) => request('PATCH', p, body: b ?? {});
}
