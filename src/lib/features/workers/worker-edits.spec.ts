import { describe, expect, it, vi } from 'vitest';
import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
import { worker } from '#lib/testing/builders.ts';
import { createWorkerEdits } from './worker-edits.ts';

function setup() {
	const writeAssessment = vi.fn(async (id: string, assessment: AssessmentOption) =>
		worker({ id, assessment })
	);
	const refresh = vi.fn(async () => {});
	return { writeAssessment, refresh, edits: createWorkerEdits({ writeAssessment, refresh }) };
}
const ada = worker({ id: 'a', name: 'Ada Example', assessment: 'Supporter' });

describe('one Assessment edit', () => {
	it('writes once, refreshes once, and Undo puts the previous value back', async () => {
		const { writeAssessment, refresh, edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		expect(report.message).toBe("Saved Ada Example's Assessment");
		expect(report.changedWorkerIds).toEqual(['a']);
		expect(writeAssessment.mock.calls).toEqual([['a', 'Leader']]);
		expect(refresh).toHaveBeenCalledTimes(1);

		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 1, remaining: 0, error: null, refreshError: null });
		expect(writeAssessment.mock.calls[1]).toEqual(['a', 'Supporter']);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('reads again, and never writes again, when only the refresh failed', async () => {
		const { writeAssessment, refresh, edits } = setup();
		refresh.mockRejectedValueOnce(new Error('offline'));
		const report = await edits.setAssessment(ada, 'Leader');
		expect(report).toMatchObject({ refreshError: 'offline' });
		expect(report.error).toBeUndefined();
		await report.retryRefresh!();
		expect(writeAssessment).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('neither refreshes nor offers Undo when the write was refused', async () => {
		const { writeAssessment, refresh, edits } = setup();
		writeAssessment.mockRejectedValueOnce(new Error('refused'));
		const report = await edits.setAssessment(ada, 'Leader');
		expect(report.error).toBe('refused');
		expect(report.undo).toBeUndefined();
		expect(refresh).not.toHaveBeenCalled();
	});
});
