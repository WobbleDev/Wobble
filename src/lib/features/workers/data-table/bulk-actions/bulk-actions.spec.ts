import { describe, expect, it, vi } from 'vitest';
import type { Worker } from '#lib/domain-vocabulary.ts';
import { worker as baseWorker } from '#lib/testing/builders.ts';
import {
	bulkValueState,
	createBulkActions,
	runSingleEdit,
	type BulkEndpoints
} from './bulk-actions.ts';
import { createWorkerEdits } from '../../worker-edits.ts';
import type { BulkCopy } from './bulk-actions-copy.ts';
import type { WorkerBatchChange } from '#lib/client/generated/WorkerBatchChange.ts';

const undo = vi.hoisted(() => vi.fn());
vi.mock('#lib/client/generated/core.ts', () => ({ core: { undo } }));
import type { DataTableEditReport } from '../features.ts';

/** The English copy the component passes in, so the reports read as users see them. */
const copy: BulkCopy = {
	assessmentField: 'Assessment',
	languagesField: 'Languages',
	reloadFailed: 'Could not reload the Workers table.',
	count: (count) => `${count} ${count === 1 ? 'worker' : 'workers'}`,
	saved: (field, count) => `Saved ${field} for ${count} ${count === 1 ? 'worker' : 'workers'}`,
	changesKept: (restored, kept) => `Put back ${restored}, left ${kept}`,
	assessmentFailed: (count) =>
		`Could not set the assessment for ${count} ${count === 1 ? 'worker' : 'workers'}.`,
	languagesFailed: (count) =>
		`Could not change the Languages for ${count} ${count === 1 ? 'worker' : 'workers'}.`,
	setFailed: (field, count) =>
		`Could not set ${field} for ${count} ${count === 1 ? 'worker' : 'workers'}.`,
	changeFailed: (field, count) =>
		`Could not change ${field} for ${count} ${count === 1 ? 'worker' : 'workers'}.`,
	deleteFailed: (count) => `Could not delete ${count} ${count === 1 ? 'worker' : 'workers'}.`,
	deleted: (count) => `${count} ${count === 1 ? 'worker' : 'workers'} deleted`
};

const department = {
	id: 'department',
	name: 'Department',
	kind: 'category' as const,
	options: ['Front of House', 'Back of House'],
	answers: [
		{ id: 'fof', value: 'Front of House' },
		{ id: 'boh', value: 'Back of House' }
	]
};
const shifts = {
	id: 'shifts',
	name: 'Shifts',
	kind: 'tag' as const,
	options: ['Dinner', 'Brunch'],
	answers: [
		{ id: 'dinner', value: 'Dinner' },
		{ id: 'brunch', value: 'Brunch' }
	]
};
const spanish = { id: 'es', name: 'Spanish' };
const polish = { id: 'pl', name: 'Polish' };

const worker = (id: string, overrides: Partial<Worker> = {}) =>
	baseWorker({
		id,
		name: `Worker ${id}`,
		assessment: 'Supporter',
		attributes: { department: 'fof', shifts: ['dinner'] },
		languages: ['es'],
		...overrides
	});

/** The report's Undo, asserted present so callers do not have to narrow it. */
function undoOf(
	report: DataTableEditReport
): () => ReturnType<NonNullable<DataTableEditReport['undo']>> {
	if (!report.undo) throw new Error('expected the report to offer an Undo');
	return report.undo;
}

/** A core that takes a batch as one edit, numbered 9, and records it. */
function endpoints() {
	undo.mockReset();
	undo.mockResolvedValue({ restored: 2, kept: 0 });
	const saveBatch = vi.fn(async (changes: WorkerBatchChange[]): Promise<number | null> =>
		changes.length ? 9 : null
	);
	const refresh = vi.fn(async () => {});
	const bulk: BulkEndpoints = { saveBatch, refresh };
	const edits = createWorkerEdits({
		writeBatch: saveBatch,
		writeAssessment: async () => {
			throw new Error('unexpected single write');
		},
		writeText: async () => {
			throw new Error('unexpected text write');
		},
		refresh
	});
	return { bulk, edits, saveBatch, refresh };
}

describe('the Workers table bulk appliers', () => {
	const two = [
		worker('a', { languages: ['es'] }),
		worker('b', { languages: ['pl'], attributes: { department: 'boh', shifts: ['brunch'] } })
	];
	type Actions = ReturnType<typeof createBulkActions>;
	const changes: [string, (actions: Actions) => Promise<DataTableEditReport>, unknown[]][] = [
		[
			'adds a Language without duplicating it',
			(actions) => actions.addLanguage(two, spanish),
			[
				{ kind: 'edit', id: 'a', change: { kind: 'languages', value: ['es'] } },
				{ kind: 'edit', id: 'b', change: { kind: 'languages', value: ['pl', 'es'] } }
			]
		],
		[
			'removes a Language',
			(actions) => actions.removeLanguage(two, polish),
			[
				{ kind: 'edit', id: 'a', change: { kind: 'languages', value: ['es'] } },
				{ kind: 'edit', id: 'b', change: { kind: 'languages', value: [] } }
			]
		],
		[
			'sets a Category',
			(actions) => actions.setCategoryValue(two, department, 'boh'),
			[
				{
					kind: 'edit',
					id: 'a',
					change: { kind: 'attribute', attributeId: 'department', value: 'boh' }
				},
				{
					kind: 'edit',
					id: 'b',
					change: { kind: 'attribute', attributeId: 'department', value: 'boh' }
				}
			]
		],
		[
			'adds a Tag',
			(actions) => actions.addTag(two, shifts, 'brunch'),
			[
				{
					kind: 'edit',
					id: 'a',
					change: { kind: 'attribute', attributeId: 'shifts', value: ['dinner', 'brunch'] }
				},
				{
					kind: 'edit',
					id: 'b',
					change: { kind: 'attribute', attributeId: 'shifts', value: ['brunch'] }
				}
			]
		],
		[
			'removes a Tag',
			(actions) => actions.removeTag(two, shifts, 'dinner'),
			[
				{
					kind: 'edit',
					id: 'a',
					change: { kind: 'attribute', attributeId: 'shifts', value: [] }
				},
				{
					kind: 'edit',
					id: 'b',
					change: { kind: 'attribute', attributeId: 'shifts', value: ['brunch'] }
				}
			]
		],
		[
			'clears Tags',
			(actions) => actions.clearTags(two, shifts),
			[
				{
					kind: 'edit',
					id: 'a',
					change: { kind: 'attribute', attributeId: 'shifts', value: [] }
				},
				{
					kind: 'edit',
					id: 'b',
					change: { kind: 'attribute', attributeId: 'shifts', value: [] }
				}
			]
		]
	];

	it.each(changes)('%s in one write, with one Undo', async (_what, run, sent) => {
		const { bulk, saveBatch, refresh } = endpoints();

		const report = await run(createBulkActions(bulk, copy));

		expect(saveBatch.mock.calls).toEqual([[sent]]);
		expect(report.message).toMatch(/^Saved .+ for 2 workers$/);
		expect(report.changedWorkerIds).toEqual(['a', 'b']);
		expect(refresh).toHaveBeenCalledTimes(1);

		const undone = await undoOf(report)();

		expect(undo.mock.calls).toEqual([[{ edit: 9 }]]);
		expect(undone).toMatchObject({ restored: 2, total: 2, remaining: 0, error: null });
		expect(undone.restoredWorkerIds).toEqual(['a', 'b']);
		expect(saveBatch).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('sets one Assessment across the selection in one write', async () => {
		const { edits, saveBatch } = endpoints();

		const report = await edits.setAssessmentForAll(two, 'Hostile');

		expect(saveBatch.mock.calls).toEqual([
			[
				[
					{ kind: 'edit', id: 'a', change: { kind: 'assessment', value: 'Hostile' } },
					{ kind: 'edit', id: 'b', change: { kind: 'assessment', value: 'Hostile' } }
				]
			]
		]);
		expect(report.message).toBe('Saved Assessment for 2 workers');
		expect(report.undo).toBeDefined();
	});

	it('says how many Workers an Undo left, and names none of them as restored', async () => {
		const { bulk } = endpoints();
		const report = await createBulkActions(bulk, copy).clearTags(two, shifts);
		undo.mockResolvedValueOnce({ restored: 1, kept: 1 });

		const undone = await undoOf(report)();

		expect(undone).toMatchObject({ restored: 1, total: 2, remaining: 0 });
		expect(undone.keptMessage).toBe('Put back 1, left 1');
		expect(undone.restoredWorkerIds).toBeUndefined();
	});

	it('names the Worker when the selection was one', async () => {
		const { edits } = endpoints();
		const report = await edits.setAssessmentForAll([worker('a')], 'Leader');
		undo.mockResolvedValueOnce({ restored: 0, kept: 1 });

		expect((await undoOf(report)()).keptMessage).toBe(
			'Worker a was changed again since, so that was left as it is.'
		);
	});

	it('reports a refused change as nothing saved, with no Undo', async () => {
		const { edits, saveBatch, refresh } = endpoints();
		saveBatch.mockRejectedValueOnce(new Error('Worker not found.'));

		const report = await edits.setAssessmentForAll(two, 'Hostile');

		expect(report).toEqual({
			message: 'Could not set the assessment for 2 workers.',
			error: 'Worker not found.',
			errorCode: undefined
		});
		// The table may still show a Worker who is gone, which would refuse the next try too.
		expect(refresh).toHaveBeenCalledTimes(1);
	});

	it('keeps Undo when only the reload failed, and retries only the reload', async () => {
		const { bulk, saveBatch, refresh } = endpoints();
		refresh.mockRejectedValueOnce(new Error('offline'));

		const report = await createBulkActions(bulk, copy).addLanguage(two, polish);

		expect(report.message).toBe('Saved Languages for 2 workers');
		expect(report.error).toBeUndefined();
		expect(report.refreshError).toBe('offline');
		expect(report.undo).toBeDefined();
		await report.retryRefresh?.();
		expect(saveBatch).toHaveBeenCalledTimes(1);
		expect(refresh).toHaveBeenCalledTimes(2);
	});

	it('offers no Undo when nothing changed, as with an empty selection', async () => {
		const { edits, refresh } = endpoints();

		const report = await edits.setAssessmentForAll([], 'Hostile');

		expect(report.message).toBe('Saved Assessment for 0 workers');
		expect(report.undo).toBeUndefined();
		expect(refresh).toHaveBeenCalledTimes(1);
	});

	it('deletes the selection in one write, with one Undo', async () => {
		const { bulk, saveBatch, refresh } = endpoints();

		const report = await createBulkActions(bulk, copy).deleteWorkers(two);

		expect(saveBatch.mock.calls).toEqual([
			[
				[
					{ kind: 'delete', id: 'a' },
					{ kind: 'delete', id: 'b' }
				]
			]
		]);
		// The rows are gone, so none is reported as changed until an Undo brings them back.
		expect(report).toEqual({ message: '2 workers deleted', undo: expect.any(Function) });
		expect(refresh).toHaveBeenCalledTimes(1);

		expect((await undoOf(report)()).restoredWorkerIds).toEqual(['a', 'b']);
	});

	it.each([
		[[...two, worker('c')], 2, 1, 'Restored 2 of 3 workers. Later changes blocked the rest.'],
		[[worker('a')], 0, 1, "Worker a couldn't be restored because of a later change."]
	])('says when a deleted Worker could not be restored', async (workers, restored, kept, says) => {
		const report = await createBulkActions(endpoints().bulk, copy).deleteWorkers(workers);
		undo.mockResolvedValueOnce({ restored, kept });

		const undone = await undoOf(report)();

		expect(undone.keptMessage).toBe(says);
		expect(undone.restoredWorkerIds).toBeUndefined();
	});

	it('reports a refused deletion as nothing deleted', async () => {
		const { bulk, saveBatch } = endpoints();
		saveBatch.mockRejectedValueOnce(new Error('Worker not found.'));

		const report = await createBulkActions(bulk, copy).deleteWorkers(two);

		expect(report.message).toBe('Could not delete 2 workers.');
		expect(report.error).toBe('Worker not found.');
		expect(report.undo).toBeUndefined();
	});
});

describe('a single-Worker edit', () => {
	/** Fakes whose nth call can be made to reject; counts every call. */
	function fakes(
		options: { applyFails?: boolean; refreshFails?: number; restoreFails?: number } = {}
	) {
		const calls = { apply: 0, restore: 0, refresh: 0 };
		let refreshFails = options.refreshFails ?? 0;
		let restoreFails = options.restoreFails ?? 0;
		undo.mockReset();
		undo.mockImplementation(async () => {
			calls.restore += 1;
			if (restoreFails-- > 0) throw new Error('restore rejected');
			return { restored: 1, kept: 0 };
		});
		return {
			calls,
			apply: async () => {
				calls.apply += 1;
				if (options.applyFails) throw new Error('write rejected');
				return 3;
			},
			refresh: async () => {
				calls.refresh += 1;
				if (refreshFails-- > 0) throw new Error('reload rejected');
			}
		};
	}

	const base = {
		workerName: 'Ana',
		summary: 'Assessment for Ana set to Ally',
		fallback: 'Could not save.'
	};
	it('reports the change and offers Undo when the write and reload succeed', async () => {
		const f = fakes();
		const report = await runSingleEdit({ ...base, ...f });

		expect(report.message).toBe(base.summary);
		expect(report.error).toBeUndefined();
		expect(report.refreshError).toBeUndefined();
		expect(report.retryRefresh).toBeUndefined();
		expect(report.undo).toBeDefined();
	});

	it('reports a failed reload separately and keeps Undo when the write landed', async () => {
		const f = fakes({ refreshFails: 1 });
		const report = await runSingleEdit({ ...base, ...f });

		expect(report.error).toBeUndefined();
		expect(report.refreshError).toBe('reload rejected');
		expect(report.retryRefresh).toBeDefined();
		expect(report.undo).toBeDefined();
	});

	it('retries only the reload, and can fail again', async () => {
		const f = fakes({ refreshFails: 2 });
		const report = await runSingleEdit({ ...base, ...f });

		await expect(report.retryRefresh!()).rejects.toThrow('reload rejected');
		await expect(report.retryRefresh!()).resolves.toBeUndefined();
		expect(f.calls.apply).toBe(1);
		expect(f.calls.refresh).toBe(3);
	});

	it('reports a failed write with no Undo, no retry and no reload', async () => {
		const f = fakes({ applyFails: true });
		const report = await runSingleEdit({ ...base, ...f });

		expect(report.error).toBe('write rejected');
		expect(report.undo).toBeUndefined();
		expect(report.retryRefresh).toBeUndefined();
		expect(f.calls.refresh).toBe(0);
	});

	it('restores and reloads on Undo', async () => {
		const f = fakes();
		const report = await runSingleEdit({ ...base, ...f });

		const result = await undoOf(report)();
		expect(result).toMatchObject({ restored: 1, total: 1, remaining: 0, error: null });
		expect(result.refreshError).toBeNull();
		expect(f.calls.refresh).toBe(2);
	});

	it('says so when the restore landed but its reload failed', async () => {
		const f = fakes();
		const failing = await runSingleEdit({
			...base,
			apply: f.apply,
			refresh: async () => {
				throw new Error('reload rejected');
			}
		});

		const result = await undoOf(failing)();
		expect(result.refreshError).toBe('reload rejected');
		expect(result.remaining).toBe(0);
		expect(result.retryRefresh).toBeDefined();
	});

	it('keeps Undo retryable when the restore fails', async () => {
		const f = fakes({ restoreFails: 1 });
		const report = await runSingleEdit({ ...base, ...f });
		const undo = undoOf(report);

		const first = await undo();
		expect(first).toMatchObject({ restored: 0, remaining: 1, error: 'restore rejected' });

		const second = await undo();
		expect(second).toMatchObject({ restored: 1, remaining: 0, error: null });
	});

	it('runs what follows an Undo only when it put the change back', async () => {
		const onUndone = vi.fn();
		const kept = await runSingleEdit({ ...base, ...fakes(), onUndone });
		undo.mockResolvedValueOnce({ restored: 0, kept: 1 });
		await undoOf(kept)();
		expect(onUndone).not.toHaveBeenCalled();

		await undoOf(await runSingleEdit({ ...base, ...fakes(), onUndone }))();
		expect(onUndone).toHaveBeenCalledTimes(1);
	});

	it('says when a deleted Worker could not be restored', async () => {
		const report = await runSingleEdit({ ...base, ...fakes(), removes: true });
		undo.mockResolvedValueOnce({ restored: 0, kept: 1 });

		expect((await undoOf(report)()).keptMessage).toMatch(
			/couldn't be restored because of a later change\.$/
		);
	});

	it('offers no Undo for a save with no edit number', async () => {
		const f = fakes({ refreshFails: 1 });
		const report = await runSingleEdit({
			...base,
			apply: async () => {},
			refresh: f.refresh
		});

		expect(report.refreshError).toBe('reload rejected');
		expect(report.retryRefresh).toBeDefined();
		expect(report.undo).toBeUndefined();
	});
});

describe('bulkValueState', () => {
	const holdsSpanish = (candidate: Worker) => candidate.languages.includes('es');

	it('answers none for an empty list', () => {
		expect(bulkValueState([], holdsSpanish)).toBe('none');
	});

	it('answers all when every Worker holds it', () => {
		expect(bulkValueState([worker('a'), worker('b')], holdsSpanish)).toBe('all');
	});

	it('answers some when one of two holds it', () => {
		const without = worker('b', { languages: [] });
		expect(bulkValueState([worker('a'), without], holdsSpanish)).toBe('some');
	});

	it('answers none when none of two holds it', () => {
		const first = worker('a', { languages: [] });
		const second = worker('b', { languages: [] });
		expect(bulkValueState([first, second], holdsSpanish)).toBe('none');
	});
});
