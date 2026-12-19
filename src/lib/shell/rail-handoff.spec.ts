import { describe, expect, it } from 'vitest';
import { detectRailCrossing } from './rail-handoff.svelte.ts';

describe('detectRailCrossing', () => {
	it('reports collapsed and expanded crossings only when the predicate changes', () => {
		expect(detectRailCrossing(false, false)).toBeNull();
		expect(detectRailCrossing(true, true)).toBeNull();
		expect(detectRailCrossing(false, true)).toBe('collapsed');
		expect(detectRailCrossing(true, false)).toBe('expanded');
	});
});
