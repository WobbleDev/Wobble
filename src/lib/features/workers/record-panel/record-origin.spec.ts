import { describe, expect, it } from 'vitest';
import { recordOriginOffsetY } from './record-origin.svelte.ts';

describe('recordOriginOffsetY', () => {
	it('returns 0 when no row rectangle is captured', () => {
		expect(recordOriginOffsetY(null, 400)).toBe(0);
		expect(recordOriginOffsetY(undefined, 400)).toBe(0);
		expect(recordOriginOffsetY(Number.NaN, 400)).toBe(0);
	});

	it('uses 8% of row-center difference from panel center', () => {
		expect(recordOriginOffsetY(500, 400)).toBe(8);
		expect(recordOriginOffsetY(300, 400)).toBe(-8);
	});

	it('clamps vertical offset to ±16 px', () => {
		expect(recordOriginOffsetY(900, 400)).toBe(16);
		expect(recordOriginOffsetY(-100, 400)).toBe(-16);
	});
});
