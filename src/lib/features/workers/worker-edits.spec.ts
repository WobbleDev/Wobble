import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '#lib/client/api-error.ts';
import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { worker } from '#lib/testing/builders.ts';
import { createWorkerEdits } from './worker-edits.ts';

const undoEdit = vi.hoisted(() =>
	vi.fn<(edit: number) => Promise<{ restored: number; kept: number }>>(async () => ({
		restored: 1,
		kept: 0
	}))
);
vi.mock('#lib/client/worker-writes-api.ts', () => ({ undoEdit }));
beforeEach(() => undoEdit.mockClear());

/** A core holding these Assessments, which another device may change with `stored.set`. */
function setup(initial: Record<string, AssessmentOption> = { a: 'Supporter' }) {
	const stored = new Map(Object.entries(initial));
	const writeAssessment = vi.fn(
		async (id: string, assessment: AssessmentOption, expected?: AssessmentOption) => {
			const previousAssessment = stored.get(id);
			if (!previousAssessment) throw new ApiError(404, 'gone', 'worker_not_found');
			if (expected && expected !== previousAssessment) {
				throw new ApiError(409, 'changed', 'assessment_changed');
			}
			stored.set(id, assessment);
			return { previousAssessment, edit: 7 };
		}
	);
	const writeText = vi.fn<(id: string, field: string, value: string) => Promise<number | null>>(
		async () => 8
	);
	const refresh = vi.fn(async () => {});
	return {
		stored,
		writeAssessment,
		writeText,
		refresh,
		edits: createWorkerEdits({ writeAssessment, writeText, refresh })
	};
}
const ada = worker({ id: 'a', name: 'Ada Example', assessment: 'Supporter' });
const bea = worker({ id: 'b', name: 'Bea Example', assessment: 'Activist' });
const cam = worker({ id: 'c', name: 'Cam Example', assessment: 'Hostile' });

describe('one Assessment edit', () => {
	it('writes once, refreshes once, and Undo takes back that edit', async () => {
		const { writeAssessment, refresh, edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		expect(report.message).toBe("Saved Ada Example's Assessment");
		expect(report.changedWorkerIds).toEqual(['a']);
		expect(writeAssessment.mock.calls).toEqual([['a', 'Leader']]);
		expect(refresh).toHaveBeenCalledTimes(1);

		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 1, remaining: 0, error: null, refreshError: null });
		expect(undone.keptMessage).toBeUndefined();
		expect(undoEdit.mock.calls).toEqual([[7]]);
		expect(writeAssessment).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('says that a later edit was left in place, and has nothing left to retry', async () => {
		const { refresh, edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		undoEdit.mockResolvedValueOnce({ restored: 0, kept: 1 });

		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 0, remaining: 0, error: null });
		expect(undone.restoredWorkerIds).toBeUndefined();
		expect(undone.keptMessage).toBe(
			'Ada Example was changed again since, so that was left as it is.'
		);
		expect(refresh).toHaveBeenCalledTimes(2);

		await report.undo!();
		expect(undoEdit).toHaveBeenCalledTimes(1);
	});

	it('says an edit the core has forgotten cannot be undone, and offers no second try', async () => {
		const { edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		undoEdit.mockRejectedValueOnce(new ApiError(409, 'gone', 'undo_expired'));
		expect(await report.undo!()).toMatchObject({
			restored: 0,
			remaining: 0,
			error: null,
			keptMessage: m.workers_change_undo_expired()
		});
	});

	it('reports any other failed Undo as one to try again', async () => {
		const { edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		undoEdit.mockRejectedValueOnce(new Error('offline'));
		expect(await report.undo!()).toMatchObject({ restored: 0, remaining: 1, error: 'offline' });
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

describe('one text field edit', () => {
	it('writes once, refreshes once, and Undo takes back that edit', async () => {
		const { writeText, refresh, edits } = setup();
		const report = await edits.setText(ada, 'name', 'Ada Renamed');
		expect(report.message).toBe("Saved Ada Example's Name");
		expect(report.changedWorkerIds).toBeUndefined();
		expect(writeText.mock.calls).toEqual([['a', 'name', 'Ada Renamed']]);
		expect(refresh).toHaveBeenCalledTimes(1);

		expect(await report.undo!()).toMatchObject({ restored: 1, remaining: 0, error: null });
		expect(undoEdit.mock.calls).toEqual([[8]]);
		expect(writeText).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('offers no Undo when the save changed nothing', async () => {
		const { writeText, edits } = setup();
		writeText.mockResolvedValueOnce(null);
		expect((await edits.setText(ada, 'name', 'Ada Example')).undo).toBeUndefined();
	});

	it('neither refreshes nor offers Undo when the write was refused, and keeps the code', async () => {
		const { writeText, refresh, edits } = setup();
		writeText.mockRejectedValueOnce(new ApiError(404, 'gone', 'worker_not_found'));
		const report = await edits.setText(ada, 'name', 'Ada Renamed');
		expect(report).toMatchObject({ error: 'gone', errorCode: 'worker_not_found' });
		expect(report.undo).toBeUndefined();
		expect(refresh).not.toHaveBeenCalled();
	});
});

describe('an Assessment for several Workers', () => {
	const held = { a: 'Supporter', b: 'Activist', c: 'Hostile' } as const;

	it('undoes the rest around a later edit, and counts both', async () => {
		const { stored, edits } = setup(held);
		const report = await edits.setAssessmentForAll([ada, bea, cam], 'Leader');
		stored.set('b', 'Disengaged');

		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 2, total: 3, remaining: 0, error: null });
		expect(undone.restoredWorkerIds).toEqual(['a', 'c']);
		expect(undone.keptMessage).toBe(
			'Undone for 2 of 3 workers. The rest had a newer Assessment, which was left as it is.'
		);
		expect(Object.fromEntries(stored)).toEqual({ a: 'Supporter', b: 'Disengaged', c: 'Hostile' });
	});

	it('still counts a kept edit after a failure in the same Undo is retried', async () => {
		const { stored, writeAssessment, edits } = setup(held);
		const report = await edits.setAssessmentForAll([ada, bea, cam], 'Leader');
		stored.set('a', 'Disengaged');
		writeAssessment.mockImplementationOnce(writeAssessment.getMockImplementation()!);
		writeAssessment.mockRejectedValueOnce(new Error('busy'));

		expect(await report.undo!()).toMatchObject({ restored: 0, remaining: 2, error: 'busy' });
		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 2, remaining: 0, error: null });
		expect(undone.keptMessage).toContain('Undone for 2 of 3 workers.');
	});

	it('says that nothing was undone when every Assessment changed since', async () => {
		const { stored, edits } = setup(held);
		const report = await edits.setAssessmentForAll([ada, bea], 'Leader');
		stored.set('a', 'Hostile').set('b', 'Hostile');
		expect((await report.undo!()).keptMessage).toBe(
			'Every Assessment was changed again since, so nothing was undone.'
		);
	});
});
