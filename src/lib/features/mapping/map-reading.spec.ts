// @module-tag mapping
import { describe, expect, it } from 'vitest';
import { assessmentCounts } from './map-reading.ts';

const workers = [
	{ assessment: 'Leader' as const },
	{ assessment: 'Leader' as const },
	{ assessment: 'Activist' as const },
	{ assessment: 'Supporter' as const },
	{ assessment: 'Disengaged' as const },
	{ assessment: 'Hostile' as const },
	{ assessment: 'Unassessed' as const },
	{ assessment: 'Unassessed' as const }
];

describe('assessmentCounts', () => {
	it('counts every Assessment including Unassessed', () => {
		expect(assessmentCounts(workers)).toEqual({
			Leader: 2,
			Activist: 1,
			Supporter: 1,
			Disengaged: 1,
			Hostile: 1,
			Unassessed: 2
		});
	});

	it('returns no keys for no workers', () => {
		expect(assessmentCounts([])).toEqual({});
	});
});
