import 'package:flutter/foundation.dart';

import 'api.dart';

const roleRank = {'viewer': 0, 'interviewer': 1, 'recruiter': 2, 'admin': 3, 'owner': 4};

/// Who is signed in, their company, and the company's feature flags.
/// Screens read flags from here, so the server decides what shows.
class Session extends ChangeNotifier {
  Map<String, dynamic>? boot;
  bool loading = false;
  String? error;

  Map<String, dynamic> get user => (boot?['user'] as Map?)?.cast<String, dynamic>() ?? {};
  Map<String, dynamic> get org => (boot?['org'] as Map?)?.cast<String, dynamic>() ?? {};
  List<String> get stages => ((boot?['stages'] as List?) ?? const []).map((e) => '$e').toList();

  dynamic flag(String key) => (boot?['flags'] as Map?)?[key];
  bool on(String key) => flag(key) != false;
  bool can(String role) => (roleRank[user['role']] ?? -1) >= (roleRank[role] ?? 99);

  Future<void> refresh() async {
    if (!Api.instance.signedIn) {
      boot = null;
      notifyListeners();
      return;
    }
    loading = true;
    notifyListeners();
    try {
      boot = (await Api.instance.get('/bootstrap') as Map).cast<String, dynamic>();
      error = null;
    } catch (e) {
      error = '$e';
    } finally {
      loading = false;
      notifyListeners();
    }
  }

  /// Returns a challenge when the account has two-step sign-in on: the code
  /// from the authenticator app then goes to [verifyCode].
  Future<String?> signIn(String email, String password) async {
    final r = await Api.instance.request('POST', '/auth/login', body: {'email': email, 'password': password}, auth: false);
    if (r['token'] == null && r['challenge'] is String) return r['challenge'] as String;
    await Api.instance.setToken(r['token'] as String);
    await refresh();
    return null;
  }

  Future<void> verifyCode(String challenge, String code) async {
    final r = await Api.instance.request('POST', '/auth/two-step/verify', body: {'challenge': challenge, 'code': code}, auth: false);
    await Api.instance.setToken(r['token'] as String);
    await refresh();
  }

  /// The company requires two-step sign-in and this person hasn't set it up.
  bool get twoStepSetupNeeded => (boot?['user'] as Map?)?['two_step_setup_needed'] == true;

  Future<void> signOut() async {
    try {
      await Api.instance.post('/auth/logout');
    } catch (_) {}
    await Api.instance.setToken(null);
    boot = null;
    notifyListeners();
  }
}
