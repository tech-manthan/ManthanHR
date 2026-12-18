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

  test('only web links from candidates are opened', () {
    expect(safeWebUri(' https://www.linkedin.com/in/ravi ')?.host, 'www.linkedin.com');
    expect(safeWebUri('http://example.com/x'), isNotNull);
    for (final bad in ['javascript:alert(1)', 'JAVASCRIPT:alert(1)', 'intent://x#Intent;end', 'tel:123', 'file:///etc/passwd', 'https://', 'https://a.com/"x', null, '']) {
      expect(safeWebUri(bad), isNull, reason: '$bad');
    }
  });

  test('plain http only for this phone and private networks', () {
    for (final ok in ['localhost', '127.0.0.1', '10.0.0.5', '192.168.1.20', '172.20.0.3', 'hr.local']) {
      expect(plainHttpAllowed(ok), isTrue, reason: ok);
    }
    for (final bad in ['hr.example.com', '8.8.8.8', '172.32.0.1', '192.169.0.1', 'localhost.evil.com', '10.0.0']) {
      expect(plainHttpAllowed(bad), isFalse, reason: bad);
    }
  });
}
