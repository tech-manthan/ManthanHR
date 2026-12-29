import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:manthanhr/api.dart';
import 'package:manthanhr/screens/approvals.dart';
import 'package:material_ui/material_ui.dart';

void main() {
  testWidgets('shows what waits on me and sends the decision', (t) async {
    Api.instance.useForTests(server: 'https://hr.test', token: 'hrs_t');
    var waiting = [
      {'id': 'a1', 'kind': 'offer', 'subject_id': 'o1', 'title': 'Offer for Asha Rao', 'requested_by': 'Riya', 'note': 'Above band', 'created_at': '2026-12-29T10:00:00Z'},
    ];
    Map? decided;
    Api.instance.client = MockClient((req) async {
      if (req.method == 'GET' && req.url.path == '/api/v1/approvals') return http.Response(jsonEncode({'waiting_on_me': waiting}), 200);
      if (req.method == 'POST' && req.url.path == '/api/v1/approvals/a1/decide') {
        decided = jsonDecode(req.body) as Map;
        waiting = [];
        return http.Response('{"ok": true}', 200);
      }
      return http.Response('{}', 404);
    });
    await t.pumpWidget(const MaterialApp(home: ApprovalsScreen()));
    await t.pumpAndSettle();
    expect(find.text('Offer for Asha Rao'), findsOneWidget);
    expect(find.text('Asked by Riya'), findsOneWidget);
    await t.enterText(find.byType(TextField), 'Fine this once');
    await t.tap(find.text('Approve'));
    await t.pumpAndSettle();
    expect(decided, {'approve': true, 'comment': 'Fine this once'});
    expect(find.text('Nothing is waiting on your approval.'), findsOneWidget);
  });
}
