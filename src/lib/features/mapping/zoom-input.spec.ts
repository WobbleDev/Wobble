// @module-tag mapping
import { describe, expect, it } from 'vitest';
import { parseZoomPercent } from './zoom-input.ts';

describe('parseZoomPercent', () => {
	it('accepts whole numbers from 40 to 400 with optional whitespace and trailing %', () => {
		expect(parseZoomPercent('40')).toBe(40);
		expect(parseZoomPercent('100')).toBe(100);
		expect(parseZoomPercent('125%')).toBe(125);
		expect(parseZoomPercent('  125 %  ')).toBe(125);
		expect(parseZoomPercent('400')).toBe(400);
		expect(parseZoomPercent('400%')).toBe(400);
	});

	it('rejects out-of-range, empty, decimal, signed, and double-percent inputs', () => {
		expect(parseZoomPercent('')).toBeUndefined();
		expect(parseZoomPercent('   ')).toBeUndefined();
		expect(parseZoomPercent('39')).toBeUndefined();
		expect(parseZoomPercent('401')).toBeUndefined();
		expect(parseZoomPercent('125%%')).toBeUndefined();
		expect(parseZoomPercent('100.5')).toBeUndefined();
		expect(parseZoomPercent('-40')).toBeUndefined();
		expect(parseZoomPercent('abc')).toBeUndefined();
	});
});
