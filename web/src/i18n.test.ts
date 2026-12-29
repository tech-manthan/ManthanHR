import { describe, expect, it } from 'vitest';
import { DICTS, translate } from './i18n';

describe('candidate page languages', () => {
  it('has every English line in Hindi, with the same blanks', () => {
    const blanks = (s: string) => (s.match(/\{\w+\}/g) || []).sort().join(',');
    for (const [k, v] of Object.entries(DICTS.en)) {
      expect(DICTS.hi[k], k).toBeTruthy();
      expect(blanks(DICTS.hi[k]), k).toBe(blanks(v));
    }
    expect(Object.keys(DICTS.hi).sort()).toEqual(Object.keys(DICTS.en).sort());
  });
  it('fills blanks and falls back to English', () => {
    expect(translate('hi', 'work_at', { company: 'Acme' })).toBe('Acme में काम करें');
    expect(translate('hi', 'no_such_key')).toBe('no_such_key');
    expect(translate('en', 'see_you', { when: '<b>' })).toBe('See you on <b>.');
  });
});
