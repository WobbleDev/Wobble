import { describe, expect, it } from 'vitest';
import { measureMarkerBounds } from './navigation-marker.svelte.ts';

describe('measureMarkerBounds', () => {
	it('computes the active item top offset and height relative to its list', () => {
		expect(measureMarkerBounds(120, 120, 36)).toEqual({ top: 0, height: 36 });
		expect(measureMarkerBounds(120, 198, 44)).toEqual({ top: 78, height: 44 });
	});
});
