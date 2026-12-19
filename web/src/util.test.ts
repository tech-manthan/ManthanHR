import { describe, expect, it } from 'vitest';
import { fmt, initials, safeHref, serverAddressProblem, scoreClass, sourceLabel, splitList, toLocalInput } from './util';
import { qs } from './api';

describe('util', () => {
  it('makes initials', () => {
    expect(initials('Asha Rao')).toBe('AR');
    expect(initials('  priya  ')).toBe('P');
    expect(initials('')).toBe('?');
  });
  it('colours scores', () => {
    expect(scoreClass(90)).toBe('sc');
    expect(scoreClass(60)).toBe('sc m');
    expect(scoreClass(10)).toBe('sc l');
  });
  it('splits skill lists', () => expect(splitList('Rust, Go\nSQL,, ')).toEqual(['Rust', 'Go', 'SQL']));
  it('labels sources', () => {
    expect(sourceLabel('google_forms')).toBe('Google Forms');
    expect(sourceLabel('job_board')).toBe('Job board');
  });
  it('formats local datetime input', () => expect(toLocalInput(new Date(2026, 11, 21, 9, 5))).toBe('2026-12-21T09:05'));
  it('builds query strings without empty values', () => {
    const s = qs({ q: 'a b', limit: 20, x: undefined, y: null, z: '' });
    expect(s.startsWith('?')).toBe(true);
    expect(s).toContain('q=a+b');
    expect(s).toContain('limit=20');
    expect(s).not.toContain('x=');
    expect(s).not.toContain('y=');
  });
});

describe('safeHref', () => {
  it('keeps web links and drops script links', () => {
    expect(safeHref(' https://www.linkedin.com/in/ravi ')).toBe('https://www.linkedin.com/in/ravi');
    for (const bad of ['javascript:alert(1)', 'JaVaScRiPt:alert(1)', ' javascript:alert(1)', 'data:text/html,x', 'https://', 'https://a.com/"x', null, '']) {
      expect(safeHref(bad as string)).toBeUndefined();
    }
  });
});

describe('serverAddressProblem', () => {
  it('needs https except on this computer or a private network', () => {
    for (const ok of ['https://hire.example.com', 'http://localhost:8080', 'http://192.168.1.5:8080', 'http://10.0.0.2', 'http://hr.local']) expect(serverAddressProblem(ok)).toBeNull();
    for (const bad of ['http://hire.example.com', 'http://8.8.8.8', 'http://172.32.0.1', 'ftp://x.com', 'javascript:alert(1)', 'https://user:pw@hire.example.com', 'nonsense']) expect(serverAddressProblem(bad)).not.toBeNull();
  });
});

describe('fmt.duration', () => {
  it('shows minutes and seconds, and hours when there are any', () => {
    expect(fmt.duration(0)).toBe('0:00');
    expect(fmt.duration(75.4)).toBe('1:15');
    expect(fmt.duration(3723)).toBe('1:02:03');
  });
});
