import 'dart:convert';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:manthanhr/api.dart';
import 'package:manthanhr/session.dart';

void main() {
  test('a password with two-step sign-in on gives a challenge, and the code finishes it', () async {
    TestWidgetsFlutterBinding.ensureInitialized();
    FlutterSecureStorage.setMockInitialValues({});
    Api.instance.useForTests(server: 'https://hr.test', token: '');
    final calls = <String>[];
    Api.instance.client = MockClient((req) async {
      calls.add(req.url.path);
      switch (req.url.path) {
        case '/api/v1/auth/login': return http.Response(jsonEncode({'two_step': true, 'challenge': 'hr2_abc'}), 200);
        case '/api/v1/auth/two-step/verify':
          expect(jsonDecode(req.body), {'challenge': 'hr2_abc', 'code': '123456'});
          return http.Response(jsonEncode({'token': 'hrs_new'}), 200);
        case '/api/v1/bootstrap':
          expect(req.headers['authorization'], 'Bearer hrs_new');
          return http.Response(jsonEncode({'user': {'role': 'recruiter', 'two_step': true}, 'org': {'name': 'Acme'}, 'flags': {}}), 200);
      }
      return http.Response('{}', 404);
    });
    final s = Session();
    final challenge = await s.signIn('a@b.com', 'pw');
    expect(challenge, 'hr2_abc');
    expect(s.boot, isNull);
    await s.verifyCode(challenge!, '123456');
    expect(s.boot?['org']['name'], 'Acme');
    expect(s.twoStepSetupNeeded, isFalse);
    expect(calls, ['/api/v1/auth/login', '/api/v1/auth/two-step/verify', '/api/v1/bootstrap']);
  });
}
