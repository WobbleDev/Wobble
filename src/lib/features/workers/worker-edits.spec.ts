import { beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '#lib/client/api-error.ts';
import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { worker } from '#lib/testing/builders.ts';
import { createWorkerEdits } from './worker-edits.ts';

const undo = vi.hoisted(() =>
	vi.fn<(input: { edit: number }) => Promise<{ restored: number; kept: number }>>(async () => ({
		restored: 1,
		kept: 0
	}))
);
vi.mock('#lib/client/generated/core.ts', () => ({ core: { undo } }));
beforeEach(() => undo.mockClear());

/** A core that holds one Worker's Assessment and numbers each kind of write apart. */
function setup() {
	const stored = new Map<string, AssessmentOption>([['a', 'Supporter']]);
	const writeAssessment = vi.fn(async (id: string, assessment: AssessmentOption) => {
		if (!stored.has(id)) throw new ApiError(404, 'gone', 'worker_not_found');
		stored.set(id, assessment);
		return 7;
	});
	const writeBatch = vi.fn(async () => 9);
	const writeText = vi.fn<(id: string, field: string, value: string) => Promise<number | null>>(
		async () => 8
	);
	const refresh = vi.fn(async () => {});
	return {
		writeAssessment,
		writeText,
		writeBatch,
		refresh,
		edits: createWorkerEdits({ writeAssessment, writeText, writeBatch, refresh })
	};
}
const ada = worker({ id: 'a', name: 'Ada Example', assessment: 'Supporter' });
const bea = worker({ id: 'b', name: 'Bea Example', assessment: 'Activist' });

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
		expect(undo.mock.calls).toEqual([[{ edit: 7 }]]);
		expect(writeAssessment).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('says that a later edit was left in place, and has nothing left to retry', async () => {
		const { refresh, edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		undo.mockResolvedValueOnce({ restored: 0, kept: 1 });

		const undone = await report.undo!();
		expect(undone).toMatchObject({ restored: 0, remaining: 0, error: null });
		expect(undone.restoredWorkerIds).toBeUndefined();
		expect(undone.keptMessage).toBe(
			'Ada Example was changed again since, so that was left as it is.'
		);
		expect(refresh).toHaveBeenCalledTimes(2);

		await report.undo!();
		expect(undo).toHaveBeenCalledTimes(1);
	});

	it('says an edit the core has forgotten cannot be undone, and offers no second try', async () => {
		const { edits } = setup();
		const report = await edits.setAssessment(ada, 'Leader');
		undo.mockRejectedValueOnce(new ApiError(409, 'gone', 'undo_expired'));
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
		undo.mockRejectedValueOnce(new Error('offline'));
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
		expect(undo.mock.calls).toEqual([[{ edit: 8 }]]);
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
	it('writes them together, and Undo takes back that one edit', async () => {
		const { writeAssessment, writeBatch, edits } = setup();
		const report = await edits.setAssessmentForAll([ada, bea], 'Leader');

		await report.undo!();

		expect(writeBatch).toHaveBeenCalledTimes(1);
		expect(writeAssessment).not.toHaveBeenCalled();
		expect(undo.mock.calls).toEqual([[{ edit: 9 }]]);
	});

	it.each([
		[
			{ restored: 2, kept: 1 },
			'Undone for 2 of 3 workers. The rest were changed again since, and left as they are.'
		],
		[{ restored: 0, kept: 2 }, 'Every worker was changed again since, so nothing was undone.']
	])('words what an Undo left: %o', async (answer, message) => {
		const { edits } = setup();
		const report = await edits.setAssessmentForAll([ada, bea], 'Leader');
		undo.mockResolvedValueOnce(answer);

		expect((await report.undo!()).keptMessage).toBe(message);
	});
});
