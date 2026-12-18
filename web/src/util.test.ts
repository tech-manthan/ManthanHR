import { describe, expect, it } from 'vitest';
import { initials, scoreClass, sourceLabel, splitList, toLocalInput } from './util';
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
