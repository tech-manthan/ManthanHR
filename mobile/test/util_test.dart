import 'package:flutter_test/flutter_test.dart';
import 'package:manthanhr/util.dart';

void main() {
  test('initials take the first and last name', () {
    expect(initials('Asha Rao'), 'AR');
    expect(initials('  priya  '), 'P');
    expect(initials('Ravi Kumar Singh'), 'RS');
    expect(initials(null), '?');
  });

  test('score colours match the web app', () {
    expect(scoreColor(80), scoreColor(75));
    expect(scoreColor(60), scoreColor(50));
    expect(scoreColor(10) == scoreColor(80), isFalse);
  });

  test('startsIn reads like a person would say it', () {
    final now = DateTime(2026, 12, 18, 10, 0);
    expect(startsIn(now.add(const Duration(minutes: 12)), now), 'Starts in 12 minutes');
    expect(startsIn(now.add(const Duration(minutes: 1)), now), 'Starts in 1 minute');
    expect(startsIn(now, now), 'Starting now');
    expect(startsIn(now.subtract(const Duration(minutes: 5)), now), 'Started 5 min ago');
  });

  test('greeting follows the time of day', () {
    expect(greeting(DateTime(2026, 1, 1, 9)), 'Good morning');
    expect(greeting(DateTime(2026, 1, 1, 14)), 'Good afternoon');
    expect(greeting(DateTime(2026, 1, 1, 20)), 'Good evening');
  });
}
