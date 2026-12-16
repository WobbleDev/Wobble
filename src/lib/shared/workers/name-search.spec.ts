import { describe, expect, it } from 'vitest';
import { workerNameForSearch } from './name-search.ts';

describe('workerNameForSearch', () => {
	it.each([
		['  MARÍA   García ', 'maria garcia'],
		['Mari\u0301a\u00a0Garci\u0301a', 'maria garcia'],
		['Renée O’Neill', "renee o'neill"],
		['Jean‑Luc', 'jean-luc'],
		['  \t ', '']
	])('reads %s as a search for %s', (name, expected) => {
		expect(workerNameForSearch(name)).toBe(expected);
	});

	it('preserves vowel signs and marks outside the Latin script', () => {
		expect(workerNameForSearch('दीपा')).toBe('दीपा');
		expect(workerNameForSearch('が')).not.toBe(workerNameForSearch('か'));
	});
});
