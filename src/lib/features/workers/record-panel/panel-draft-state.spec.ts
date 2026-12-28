import { afterEach, describe, expect, it, vi } from 'vitest';

import type { Worker } from '#lib/domain-vocabulary.ts';
import { worker as baseWorker } from '#lib/testing/builders.ts';
import { scriptFetch, type ScriptedReply } from '#lib/testing/http.ts';
import {
	hurryDraftWrites,
	settleDraftWrites,
	type WorkerDraft,
	type WorkerDraftInput
} from '#lib/client/worker-drafts-api.ts';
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

/** The reply the draft read action answers: the draft value or null. */
function draftReply(draft: WorkerDraft | null): ScriptedReply {
	return { body: draft };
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
			'CALL readDraft': () => draftReply(storedDraft({ pendingNote: { text: 'Call back' } }))
		});
		const state = new PanelDraftState();

		await state.load(worker(), []);

		expect(calls).toContainEqual(
			expect.objectContaining({ method: 'CALL', path: 'readDraft', body: { id: 'w1' } })
		);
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
				'CALL readDraft': () => draftReply(null)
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

			expect(calls.map((call) => [call.path, call.body])).toEqual([['readDraft', { id: 'w3' }]]);
			expect(state.ready).toBe(true);
		} finally {
			vi.useRealTimers();
		}
	});

	it('flags a stored draft whose record moved on since it was taken', async () => {
		scriptFetch({ 'CALL readDraft': () => draftReply(storedDraft()) });
		const state = new PanelDraftState();

		await state.load(worker({ phone: '555-0100' }), []);

		expect(state.baseChanged).toBe(true);
	});

	it('forgets a stored draft that reopens nothing', async () => {
		const { calls } = scriptFetch({
			'CALL readDraft': () => draftReply(storedDraft({ update: { ...base! } })),
			'CALL deleteDraft': () => ({ body: 'w1' })
		});
		const state = new PanelDraftState();

		await state.load(worker(), []);

		expect(calls).toContainEqual(
			expect.objectContaining({
				method: 'CALL',
				path: 'deleteDraft',
				body: { id: 'w1' }
			})
		);
		expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
		expect(state.stored).toBe(false);
		expect(state.ready).toBe(true);
	});

	it('still shows the record when the stored draft cannot be read', async () => {
		scriptFetch({
			'CALL readDraft': () => {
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
				'CALL readDraft': () => draftReply(null)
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

			expect(calls.map((call) => [call.path, call.body])).toEqual([['readDraft', { id: 'w1' }]]);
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
				'CALL readDraft': () => (++reads === 1 ? slowReply : draftReply(null))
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
				'CALL readDraft': ({ body }) =>
					(body as { id: string }).id === 'w1'
						? new Promise<ScriptedReply>((resolve) => {
								release = resolve;
							})
						: draftReply(null)
			});
			const state = new PanelDraftState();
			const first = state.load(worker(), []);
			// The first read is in flight before the panel moves on.
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);

			const second = state.load(worker({ id: 'w2', name: 'Grace' }), []);
			release(draftReply(storedDraft()));
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);
			await Promise.all([first, second]);

			expect(calls.map((call) => [call.path, call.body])).toEqual([
				['readDraft', { id: 'w1' }],
				['readDraft', { id: 'w2' }]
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
				'CALL readDraft': () =>
					new Promise<ScriptedReply>((resolve) => {
						release = resolve;
					}),
				'CALL deleteDraft': () => ({ body: 'w1' })
			});
			const state = new PanelDraftState();
			const first = state.load(worker(), []);
			await vi.advanceTimersByTimeAsync(DRAFT_READ_SETTLE_MS);

			state.leave();
			release(draftReply(storedDraft({ update: base! })));
			await first;

			expect(calls.map((call) => call.path)).toEqual(['readDraft']);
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
					'CALL readDraft': () => draftReply(null),
					'CALL saveDraft': () =>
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
				release(
					status === 200 ? { status } : { status, body: { code: 'unexpected', message: 'fail' } }
				);
				await save;

				expect(state.status).toBe('unsaved');
			} finally {
				vi.useRealTimers();
			}
		}
	);

	it('keeps newer typing marked unsaved when a previous save succeeds', async () => {
		scriptFetch({
			'CALL readDraft': () => draftReply(null),
			'CALL saveDraft': () => ({})
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		const saving = state.save('w1', storedDraft());
		state.markUnsaved();
		await saving;
		expect(state.stored).toBe(true);
		expect(state.status).toBe('unsaved');
	});

	it.each([
		{ stored: null, sent: ['readDraft', 'saveDraft'] },
		{ stored: storedDraft(), sent: ['readDraft'] }
	])('saves typing from before the read only when no draft is stored', async ({ stored, sent }) => {
		const { calls } = scriptFetch({
			'CALL readDraft': () => draftReply(stored),
			'CALL saveDraft': () => ({})
		});
		const state = new PanelDraftState();
		void state.load(worker(), []);

		const saving = state.save('w1', storedDraft({ update: { ...base!, phone: '555' } }));
		state.leave();
		await saving;

		expect(calls.map((call) => call.path)).toEqual(sent);
	});

	it('cleans up a successful save acknowledged after the editor closes', async () => {
		const { calls } = scriptFetch({
			'CALL readDraft': () => draftReply(null),
			'CALL saveDraft': () => ({}),
			'CALL deleteDraft': () => ({ body: 'w1' })
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		state.markUnsaved();
		const saving = state.save('w1', storedDraft());
		state.markClean();
		await saving;

		expect(calls.map((call) => call.path)).toEqual(['readDraft', 'saveDraft', 'deleteDraft']);
		expect(state.status).toBe('idle');
		expect(state.stored).toBe(false);
	});

	/** A draft save the test answers by hand, after the panel has moved on. */
	async function heldSave() {
		const replies: (() => void)[] = [];
		const { calls } = scriptFetch({
			'CALL readDraft': () => draftReply(null),
			'CALL saveDraft': () =>
				new Promise<ScriptedReply>((resolve) => {
					replies.push(() => resolve({}));
				}),
			'CALL deleteDraft': () => ({ body: 'w1' })
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);
		state.markUnsaved();
		const saving = state.save('w1', storedDraft());
		const deletes = () => calls.filter((call) => call.path === 'deleteDraft').length;
		/** Answers one held save, once it has been sent. */
		const release = async (save = 0) => {
			await vi.waitFor(() => expect(replies.length).toBeGreaterThan(save));
			replies[save]();
		};
		return { state, saving, deletes, release };
	}

	it('deletes a draft whose save lands after its editors closed and the panel moved on', async () => {
		const { state, saving, deletes, release } = await heldSave();

		state.markClean();
		await state.load(worker({ id: 'w2' }), []);
		await release();
		await saving;

		expect(deletes()).toBe(1);
	});

	it('keeps unsaved input whose draft save lands after the panel moved on', async () => {
		const { state, saving, deletes, release } = await heldSave();

		await state.load(worker({ id: 'w2' }), []);
		// The next Worker has nothing open, which says nothing about the one left.
		state.markClean();
		await release();
		await saving;

		expect(deletes()).toBe(0);
	});

	it('keeps unsaved input when the same Worker is selected again before the reply', async () => {
		const { state, saving, deletes, release } = await heldSave();

		await state.load(worker({ id: 'w2' }), []);
		await state.load(worker(), []);
		await release();
		await saving;

		expect(state.restored.name).toBe('Ada L.');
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
			await release(0);
			await release(1);
			await Promise.all([saving, newer]);

			expect(deletes()).toBe(0);
		}
	);

	it('deletes a draft whose save lands after Discard them', async () => {
		const { state, saving, deletes, release } = await heldSave();

		const discarding = state.discard();
		await state.load(worker({ id: 'w2' }), []);
		await release();
		await Promise.all([saving, discarding]);

		// Sent once, behind the save it discards.
		expect(deletes()).toBe(1);
	});

	/**
	 * A core that handles each draft write when the test lets it, in any order, and keeps
	 * what it handled last: the desktop shell promises no order between two requests.
	 */
	function unorderedCore() {
		let stored: WorkerDraftInput | null = null;
		const held: { handle: (status?: number) => void; handleUnanswered: () => () => void }[] = [];
		const write = (next: () => WorkerDraftInput | null) =>
			new Promise<ScriptedReply>((resolve) => {
				held.push({
					handle: (status = 200) => {
						if (status === 200) stored = next();
						resolve(
							status === 200
								? { status }
								: { status, body: { code: 'unexpected', message: 'fail' } }
						);
					},
					/** Stores now; the returned call sends the reply. */
					handleUnanswered: () => {
						stored = next();
						return () => resolve({});
					}
				});
			});
		const { calls } = scriptFetch({
			'CALL readDraft': ({ body }) => {
				const { id } = body as { id: string };
				return draftReply(
					id === 'w1' && stored ? { ...stored, updatedAt: '2026-10-20T08:00:00.000Z' } : null
				);
			},
			'CALL saveDraft': ({ body }) => {
				const draft = { ...(body as WorkerDraftInput & { id?: string }) };
				delete draft.id;
				return write(() => draft);
			},
			'CALL deleteDraft': () => write(() => null)
		});
		/** Handles whatever is waiting, newest first, until nothing is. */
		const handleNewestFirst = async () => {
			while (held.length) {
				held.pop()!.handle();
				await new Promise((resolve) => setTimeout(resolve, 0));
			}
		};
		return { calls, held, handleNewestFirst, stored: () => stored };
	}

	const emailDraft = storedDraft({ update: { ...base!, email: 'half@' } });
	const phoneDraft = storedDraft({ update: { ...base!, email: 'half@', phone: '555' } });

	/** Types on w1, leaves for w2, then comes back on a new panel. */
	async function typeLeaveAndReturn(first: WorkerDraftInput) {
		const state = new PanelDraftState();
		await state.load(worker(), []);
		state.markUnsaved();
		const saving = state.save('w1', first);
		await state.load(worker({ id: 'w2' }), []);
		state.leave();
		const next = new PanelDraftState();
		await next.load(worker(), []);
		return { next, saving };
	}

	it('keeps the newer draft when the core would handle the older save last', async () => {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		const newer = next.save('w1', phoneDraft);

		await core.handleNewestFirst();
		await Promise.all([saving, newer]);

		expect(core.stored()?.update.phone).toBe('555');
		expect(next.status).toBe('stored');
	});

	it('leaves no draft when the core would handle a save after the delete that follows it', async () => {
		const core = unorderedCore();
		const state = new PanelDraftState();
		await state.load(worker(), []);
		const saving = state.save('w1', emailDraft);
		state.markClean();

		await core.handleNewestFirst();
		await saving;

		expect(core.stored()).toBeNull();
	});

	it('reopens the newest input while its save is still on the way', async () => {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);

		expect(next.restored.email).toBe('half@');
		await core.handleNewestFirst();
		await saving;
	});

	it('still sends the newer draft after the save ahead of it fails', async () => {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		const newer = next.save('w1', phoneDraft);

		core.held.shift()!.handle(500);
		await new Promise((resolve) => setTimeout(resolve, 0));
		await core.handleNewestFirst();
		await Promise.all([saving, newer]);

		expect(core.stored()?.update.phone).toBe('555');
	});

	it('sends a waiting draft at once when the page is going, and again after', async () => {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		const newer = next.save('w1', phoneDraft);

		hurryDraftWrites();
		expect(core.held).toHaveLength(2);

		await core.handleNewestFirst();
		await Promise.all([saving, newer]);
		expect(core.stored()?.update.phone).toBe('555');
	});

	it('keeps typing newer than the copy sent as the page was hidden', async () => {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		const newer = next.save('w1', phoneDraft);
		hurryDraftWrites();
		// The page lives on, and the core is slow with that copy only.
		const [copy] = core.held.splice(1, 1);
		await core.handleNewestFirst();
		await Promise.all([saving, newer]);
		next.markUnsaved();
		const last = next.save(
			'w1',
			storedDraft({ update: { ...base!, email: 'half@', phone: '55501' } })
		);
		await core.handleNewestFirst();
		await last;
		expect(core.stored()?.update.phone).toBe('55501');

		copy.handle();
		await new Promise((resolve) => setTimeout(resolve, 0));
		await core.handleNewestFirst();

		expect(core.stored()?.update.phone).toBe('55501');
	});

	/** A first save with no answer yet, and newer typing waiting behind it. */
	async function stalledSave() {
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		vi.useFakeTimers();
		const newer = next.save('w1', phoneDraft);
		return { core, done: Promise.all([saving, newer]) };
	}

	it('sends the newer draft after a while when a save is never answered', async () => {
		try {
			const { core, done } = await stalledSave();
			await vi.advanceTimersByTimeAsync(9_999);
			expect(core.held).toHaveLength(1);
			await vi.advanceTimersByTimeAsync(1);
			expect(core.held).toHaveLength(2);
			core.held.pop()!.handle();
			await done;
			expect(core.stored()?.update.phone).toBe('555');

			// The first one is handled after all: the newer draft is sent over it again.
			core.held.pop()!.handle();
			await vi.advanceTimersByTimeAsync(0);
			expect(core.stored()?.update.phone).toBe('');
			core.held.pop()!.handle();
			await vi.advanceTimersByTimeAsync(0);
			expect(core.stored()?.update.phone).toBe('555');
			expect(core.held).toHaveLength(0);
		} finally {
			vi.useRealTimers();
		}
	});

	it('sends the newest again when the old save is answered before the newer one is', async () => {
		try {
			const { core, done } = await stalledSave();
			await vi.advanceTimersByTimeAsync(10_000);
			const answerNewer = core.held.pop()!.handleUnanswered();
			core.held.pop()!.handle();
			await vi.advanceTimersByTimeAsync(0);
			answerNewer();
			await vi.advanceTimersByTimeAsync(0);

			vi.useRealTimers();
			await core.handleNewestFirst();
			await done;
			expect(core.stored()?.update.phone).toBe('555');
		} finally {
			vi.useRealTimers();
		}
	});

	it('stops waiting to quit after two seconds, and sends what still waits', async () => {
		try {
			const { core, done } = await stalledSave();
			let quit = false;
			void settleDraftWrites().then(() => (quit = true));
			await vi.advanceTimersByTimeAsync(1_999);
			expect(core.held).toHaveLength(1);
			await vi.advanceTimersByTimeAsync(1);
			expect(core.held).toHaveLength(2);
			// The copy just sent gets half a second before the app may exit.
			await vi.advanceTimersByTimeAsync(499);
			expect(quit).toBe(false);
			await vi.advanceTimersByTimeAsync(1);
			expect(quit).toBe(true);

			vi.useRealTimers();
			await core.handleNewestFirst();
			await done;
		} finally {
			vi.useRealTimers();
		}
	});

	it('sends a waiting draft to the Worksite it was typed in', async () => {
		let active = 'first';
		vi.stubGlobal('localStorage', { getItem: () => active });
		const core = unorderedCore();
		const { next, saving } = await typeLeaveAndReturn(emailDraft);
		next.markUnsaved();
		const newer = next.save('w1', phoneDraft);
		active = 'second';

		await core.handleNewestFirst();
		await Promise.all([saving, newer]);

		const sent = vi.mocked(fetch).mock.calls.map(([, init]) => JSON.parse(String(init?.body)));
		const saves = sent.filter((call) => call.action === 'saveDraft');
		expect(saves.map((call) => call.worksite)).toEqual(['first', 'first']);
	});

	it('reopens only the Attributes and Note edits that differ from the record', async () => {
		const update = {
			...base!,
			attributes: { saved: 'Yes', changed: 'Yes' },
			notes: base!.notes.map((note) => ({ ...note, text: 'Saved' }))
		};
		scriptFetch({ 'CALL readDraft': () => draftReply(storedDraft({ update })) });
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
		scriptFetch({ 'CALL readDraft': () => draftReply(storedDraft({ update })) });
		const state = new PanelDraftState();

		await state.load(worker({ email: 'ada@new.example.test' }), []);

		expect(state.restored).toEqual({ phone: '(555) 01', noteEdits: {}, attributes: {} });
	});

	it('Discard forgets the stored draft and closes what it reopened', async () => {
		const { calls } = scriptFetch({
			'CALL readDraft': () => draftReply(storedDraft()),
			'CALL deleteDraft': () => ({ body: 'w1' })
		});
		const state = new PanelDraftState();
		await state.load(worker(), []);

		await state.discard();

		expect(calls).toContainEqual(
			expect.objectContaining({
				method: 'CALL',
				path: 'deleteDraft',
				body: { id: 'w1' }
			})
		);
		expect(state.restored).toEqual({ noteEdits: {}, attributes: {} });
		expect(state.restoredAt).toBeNull();
		expect(state.stored).toBe(false);
	});
});
