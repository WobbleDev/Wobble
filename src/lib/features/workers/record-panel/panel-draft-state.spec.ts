import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Worker } from '#lib/domain-vocabulary.ts';
import { worker as baseWorker } from '#lib/testing/builders.ts';
import { scriptFetch, type ScriptedReply } from '#lib/testing/http.ts';
import type { WorkerDraft, WorkerDraftInput } from '#lib/client/worker-drafts-api.ts';
import { DRAFT_READ_SETTLE_MS, PanelDraftState } from './panel-draft-state.svelte.ts';

const worker = (extra: Partial<Worker> = {}) =>
	baseWorker({
		name: 'Ada Lovelace',
		email: 'ada@example.test',
		assessment: 'Supporter',
		notes: [{ id: 'n1', text: 'Old', timestamp: '2024-01-01T09:00:00.000Z' }],
		...extra
	});

/** The record as a stored draft's `base`: the Worker as the whole-record update shape. */
const base: WorkerDraftInput['base'] = {
	name: 'Ada Lovelace',
	email: 'ada@example.test',
	phone: '',
	assessment: 'Supporter',
	attributes: {},
	agitations: [],
	languages: [],
	relationships: [],
	notes: [{ id: 'n1', text: 'Old', timestamp: '2024-01-01T09:00:00.000Z' }]
};

function storedDraft(overrides: Partial<WorkerDraft> = {}): WorkerDraft {
	return {
		update: { ...base!, name: 'Ada L.' },
		pendingNote: { text: '' },
		base,
		updatedAt: '2026-10-20T08:00:00.000Z',
		...overrides
	};
}

/** The reply the draft read route answers: a draft, JSON-encoded the way the core sends it. */
function draftReply(draft: WorkerDraft | null): ScriptedReply {
	return { body: { draft } };
}

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('PanelDraftState', () => {
	it('holds no open editors on a fresh panel', () => {
		const state = new PanelDraftState();

		expect(state.open).toEqual({ noteEdits: {}, attributes: {} });
		expect(state.ready).toBe(false);
	});

	it('is back to no open editors when every edit is reverted', () => {
		const state = new PanelDraftState();

		state.setField('name', 'Grace');
		state.setComposer({ text: 'Half a note' });
		state.setNoteEdit('n1', { text: 'Edited' });
		expect(state.open).toEqual({
			name: 'Grace',
			composer: { text: 'Half a note' },
			noteEdits: { n1: { text: 'Edited' } },
			attributes: {}
		});

		state.setField('name', undefined);
		state.setComposer(undefined);
		state.setNoteEdit('n1', undefined);

		expect(state.open).toEqual({ noteEdits: {}, attributes: {} });
	});

	it('reopens the editors a stored draft changed, and says when it was taken', async () => {
		const { calls } = scriptFetch({
			'GET /api/worker-drafts/w1': () =>
				draftReply(storedDraft({ pendingNote: { text: 'Call back' } }))
		});
		const state = new PanelDraftState();

		await state.load(worker(), []);

		expect(calls).toContainEqual({ method: 'GET', path: '/api/worker-drafts/w1', body: undefined });
		expect(state.restored).toEqual({
			name: 'Ada L.',
			composer: { text: 'Call back' },
			noteEdits: {},
			attributes: {}
		});
		expect(state.restoredAt).toBe('2026-10-20T08:00:00.000Z');
		expect(state.baseChanged).toBe(false);
		expect(state.stored).toBe(true);
		expect(state.ready).toBe(true);
		expect(state.editorRevision).toBe(1);
	});

	it('reads only the draft of the Worker a key run settles on', async () => {
		vi.useFakeTimers();
		try {
			const { calls } = scriptFetch({
				'GET /api/worker-drafts/w3': () => draftReply(null)
			});
			const state = new PanelDraftState();

			const first = state.load(worker({ id: 'w1' }), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS - 1);
			const second = state.load(worker({ id: 'w2' }), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS - 1);
			const third = state.load(worker({ id: 'w3' }), []);
			expect(state.ready).toBe(false);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			await Promise.all([first, second, third]);

			expect(calls.map((call) => call.path)).toEqual(['/api/worker-drafts/w3']);
			expect(state.ready).toBe(true);
		} finally {
			vi.useRealTimers();
		}
	});

	it('flags a stored draft whose record moved on since it was taken', async () => {
		scriptFetch({ 'GET /api/worker-drafts/w1': () => draftReply(storedDraft()) });
		const state = new PanelDraftState();

		await state.load(worker({ phone: '555-0100' }), []);

		expect(state.baseChanged).toBe(true);
	});

	it('forgets a stored draft that reopens nothing', async () => {
		const { calls } = scriptFetch({
			'GET /api/worker-drafts/w1': () => draftReply(storedDraft({ update: { ...base! } })),
			'DELETE /api/worker-drafts/w1': () => ({})
		});
		const state = new PanelDraftState();

		await state.load(worker(), []);

		expect(calls).toContainEqual({
			method: 'DELETE',
			path: '/api/worker-drafts/w1',
			body: undefined
		});
		expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
		expect(state.stored).toBe(false);
		expect(state.ready).toBe(true);
	});

	it('still shows the record when the stored draft cannot be read', async () => {
		scriptFetch({
			'GET /api/worker-drafts/w1': () => {
				throw new Error('unreadable');
			}
		});
		const state = new PanelDraftState();

		await state.load(worker(), []);

		expect(state.ready).toBe(true);
		expect(state.stored).toBe(false);
		expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
	});

	it('is ready at once with no Worker selected', async () => {
		const { calls } = scriptFetch({});
		const state = new PanelDraftState();

		await state.load(null, []);

		expect(state.ready).toBe(true);
		expect(calls).toEqual([]);
	});

	it('waits for the latest selection to settle even when returning to the same Worker', async () => {
		vi.useFakeTimers();
		try {
			const { calls } = scriptFetch({
				'GET /api/worker-drafts/w1': () => draftReply(null)
			});
			const state = new PanelDraftState();

			const first = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS - 1);
			const next = state.load(worker({ id: 'w2' }), []);
			const back = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(1);
			expect(calls).toHaveLength(0);
			expect(state.ready).toBe(false);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			await Promise.all([first, next, back]);

			expect(calls.map((call) => call.path)).toEqual(['/api/worker-drafts/w1']);
			expect(state.ready).toBe(true);
		} finally {
			vi.useRealTimers();
		}
	});

	it('ignores an old draft that arrives after returning to the same Worker and typing', async () => {
		vi.useFakeTimers();
		try {
			let release: (reply: ScriptedReply) => void = () => {};
			const slowReply = new Promise<ScriptedReply>((resolve) => {
				release = resolve;
			});
			let reads = 0;
			scriptFetch({
				'GET /api/worker-drafts/w1': () => (++reads === 1 ? slowReply : draftReply(null))
			});
			const state = new PanelDraftState();
			const first = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			const next = state.load(worker({ id: 'w2' }), []);
			const back = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			await Promise.all([next, back]);
			state.setField('name', 'Ada B.');

			release(draftReply(storedDraft()));
			await first;

			expect(reads).toBe(2);
			expect(state.editorRevision).toBe(0);
			expect(state.open.name).toBe('Ada B.');
			expect(state.restoredAt).toBeNull();
			expect(state.stored).toBe(false);
		} finally {
			vi.useRealTimers();
		}
	});

	it('drops a late stored draft for a Worker the panel has since left', async () => {
		vi.useFakeTimers();
		try {
			let release: (reply: ScriptedReply) => void = () => {};
			const { calls } = scriptFetch({
				'GET /api/worker-drafts/w1': () =>
					new Promise<ScriptedReply>((resolve) => {
						release = resolve;
					}),
				'GET /api/worker-drafts/w2': () => draftReply(null)
			});
			const state = new PanelDraftState();
			const first = state.load(worker(), []);
			// The first read is in flight before the panel moves on.
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);

			const second = state.load(worker({ id: 'w2', name: 'Grace' }), []);
			release(draftReply(storedDraft()));
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			await Promise.all([first, second]);

			expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual([
				'GET /api/worker-drafts/w1',
				'GET /api/worker-drafts/w2'
			]);
			expect(state.workerId).toBe('w2');
			expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
			expect(state.stored).toBe(false);
		} finally {
			vi.useRealTimers();
		}
	});

	it('leaving the panel cancels a pending read before it can remove a newer draft', async () => {
		vi.useFakeTimers();
		try {
			let release: (reply: ScriptedReply) => void = () => {};
			const { calls } = scriptFetch({
				'GET /api/worker-drafts/w1': () =>
					new Promise<ScriptedReply>((resolve) => {
						release = resolve;
					}),
				'DELETE /api/worker-drafts/w1': () => ({})
			});
			const state = new PanelDraftState();
			const first = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);

			state.leave();
			release(draftReply(storedDraft({ update: base! })));
			await first;

			expect(calls.map((call) => call.method)).toEqual(['GET']);
			expect(state.workerId).toBeNull();
		} finally {
			vi.useRealTimers();
		}
	});

	it.each([200, 500])(
		'ignores an earlier visit’s draft save response (HTTP %s)',
		async (status) => {
			vi.useFakeTimers();
			try {
				let release: (reply: ScriptedReply) => void = () => {};
				scriptFetch({
					'GET /api/worker-drafts/w1': () => draftReply(null),
					'PUT /api/worker-drafts/w1': () =>
						new Promise<ScriptedReply>((resolve) => {
							release = resolve;
						})
				});
				const state = new PanelDraftState();
				const first = state.load(worker(), []);
				await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
				await first;
				const save = state.save('w1', storedDraft());
				const next = state.load(worker({ id: 'w2' }), []);
				const back = state.load(worker(), []);
				await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
				await Promise.all([next, back]);
				state.markUnsaved();
				release({ status });
				await save;

				expect(state.status).toBe('unsaved');
				expect(state.stored).toBe(false);
			} finally {
				vi.useRealTimers();
			}
		}
	);

	it('keeps newer typing marked unsaved when a previous save succeeds', async () => {
		scriptFetch({
			'GET /api/worker-drafts/w1': () => draftReply(null),
			'PUT /api/worker-drafts/w1': () => ({})
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		const saving = state.save('w1', storedDraft());
		state.markUnsaved();
		await saving;
		expect(state.stored).toBe(true);
		expect(state.status).toBe('unsaved');
	});

	it('cleans up a successful save acknowledged after the editor closes', async () => {
		const { calls } = scriptFetch({
			'GET /api/worker-drafts/w1': () => draftReply(null),
			'PUT /api/worker-drafts/w1': () => ({}),
			'DELETE /api/worker-drafts/w1': () => ({})
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		state.markUnsaved();
		const saving = state.save('w1', storedDraft());
		state.markClean();
		await saving;

		expect(calls.map((call) => call.method)).toEqual(['GET', 'PUT', 'DELETE']);
		expect(state.status).toBe('idle');
		expect(state.stored).toBe(false);
	});

	/** A draft save the test answers by hand, after the panel has moved on. */
	async function heldSave() {
		const replies: (() => void)[] = [];
		const { calls } = scriptFetch({
			'GET /api/worker-drafts/w1': () => draftReply(null),
			'GET /api/worker-drafts/w2': () => draftReply(null),
			'PUT /api/worker-drafts/w1': () =>
				new Promise<ScriptedReply>((resolve) => {
					replies.push(() => resolve({}));
				}),
			'DELETE /api/worker-drafts/w1': () => ({})
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		state.markUnsaved();
		const saving = state.save('w1', storedDraft());
		const deletes = () => calls.filter((call) => call.method === 'DELETE').length;
		return { state, saving, deletes, release: (save = 0) => replies[save]() };
	}

	it('deletes a draft whose save lands after its editors closed and the panel moved on', async () => {
		const { state, saving, deletes, release } = await heldSave();

		state.markClean();
		await state.load(worker({ id: 'w2' }), []);
		release();
		await saving;

		expect(deletes()).toBe(1);
	});

	it('keeps unsaved input whose draft save lands after the panel moved on', async () => {
		const { state, saving, deletes, release } = await heldSave();

		await state.load(worker({ id: 'w2' }), []);
		// The next Worker has nothing open, which says nothing about the one left.
		state.markClean();
		release();
		await saving;

		expect(deletes()).toBe(0);
	});

	it('keeps unsaved input when the same Worker is selected again before the reply', async () => {
		const { state, saving, deletes, release } = await heldSave();

		await state.load(worker({ id: 'w2' }), []);
		await state.load(worker(), []);
		state.markClean();
		release();
		await saving;

		expect(deletes()).toBe(0);
	});

	it.each(['the same panel', 'a new panel'])(
		'keeps a newer draft from %s when an obsolete save answers last',
		async (where) => {
			const { state, saving, deletes, release } = await heldSave();
			state.markClean();
			await state.load(worker({ id: 'w2' }), []);

			const next = where === 'a new panel' ? new PanelDraftState() : state;
			if (next !== state) state.leave();
			await next.load(worker(), []);
			next.markUnsaved();
			const newer = next.save('w1', storedDraft());
			release(0);
			await saving;
			release(1);
			await newer;

			expect(deletes()).toBe(0);
		}
	);

	it('deletes a draft whose save lands after Discard them', async () => {
		const { state, saving, deletes, release } = await heldSave();

		await state.discard();
		await state.load(worker({ id: 'w2' }), []);
		release();
		await saving;

		// One from Discard itself, one for the save that landed after it.
		expect(deletes()).toBe(2);
	});

	it('reopens only the Attributes and Note edits that differ from the record', async () => {
		const update = {
			...base!,
			attributes: { saved: 'Yes', changed: 'Yes' },
			notes: base!.notes.map((note) => ({ ...note, text: 'Saved' }))
		};
		scriptFetch({ 'GET /api/worker-drafts/w1': () => draftReply(storedDraft({ update })) });
		const state = new PanelDraftState();
		const notes = [
			{ id: 'n1', text: 'Saved', timestamp: '2024-01-01T09:00:00.000Z' },
			{ id: 'n2', text: 'Old', timestamp: '2024-01-02T09:00:00.000Z' }
		];

		await state.load(worker({ attributes: { saved: 'Yes', changed: 'No' }, notes }), []);

		expect(state.restored).toEqual({ noteEdits: {}, attributes: { changed: 'Yes' } });
	});

	it('does not reopen an editor that would hold what the record already holds', async () => {
		const update = { ...base!, email: 'ada@new.example.test', phone: '(555) 01' };
		scriptFetch({ 'GET /api/worker-drafts/w1': () => draftReply(storedDraft({ update })) });
		const state = new PanelDraftState();

		await state.load(worker({ email: 'ada@new.example.test' }), []);

		expect(state.restored).toEqual({ phone: '(555) 01', noteEdits: {}, attributes: {} });
	});

	it('Discard forgets the stored draft and closes what it reopened', async () => {
		const { calls } = scriptFetch({
			'GET /api/worker-drafts/w1': () => draftReply(storedDraft()),
			'DELETE /api/worker-drafts/w1': () => ({})
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);

		await state.discard();

		expect(calls).toContainEqual({
			method: 'DELETE',
			path: '/api/worker-drafts/w1',
			body: undefined
		});
		expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
		expect(state.restoredAt).toBeNull();
		expect(state.stored).toBe(false);
	});
});
