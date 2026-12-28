/**
 * The selected Worker's draft in the record panel: what each open editor holds now,
 * what a stored draft reopens, and the restored-draft message. One per panel.
 */
import { getContext, setContext } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import type {
	Worker,
	WorkerAttributeDefinition,
	WorkerAttributeValue
} from '#lib/domain-vocabulary.ts';
import { core } from '#lib/client/generated/core.ts';
import {
	addWorkerDraft,
	deleteWorkerDraft,
	pendingDraftWrite,
	saveWorkerDraft,
	type WorkerDraftInput,
	type PendingNoteDraft
} from '#lib/client/worker-drafts-api.ts';
import {
	draftBaseChanged,
	draftDifferences,
	type DraftDifference,
	hasOpenEditors,
	noEditors,
	readPanelDraft,
	withoutSavedInput,
	type OpenEditors,
	type PanelTextField
} from './panel-draft.ts';

const KEY = Symbol('panel-draft');

/**
 * How long a newly selected Worker must stay selected before its stored draft is read.
 * Holding an arrow key selects a Worker per press; reading each one's draft would be an
 * HTTP GET per press, so only the Worker the run settles on is read.
 */
export const DRAFT_READ_SETTLE_MS = 150;

export class PanelDraftState {
	/** What the open editors hold now. */
	open = $state<OpenEditors>(noEditors());
	/** What a stored draft asks editors to reopen with, read once when they mount. */
	restored = $state<OpenEditors>(noEditors());
	restoredAt = $state<string | null>(null);
	baseChanged = $state(false);
	/** Where a restored draft and the saved record now disagree; shown when the base changed. */
	differences = $state<DraftDifference[]>([]);
	/** Whether open input is unsaved, and whether the core holds it as a draft yet. */
	status = $state<'idle' | 'unsaved' | 'stored' | 'failed'>('idle');
	/** False while the selected Worker's stored draft is being read. The record shows
	 *  regardless; this only holds back saving a new draft until the stored one is known. */
	ready = $state(false);
	/** Remount the editors only when this visit restores or discards a draft. */
	editorRevision = $state(0);
	/** Whether the core holds, or is being sent, a draft for `workerId`. Not reactive on purpose. */
	stored = false;
	workerId: string | null = null;
	// A Worker can be selected again while a request from the first visit is still in flight.
	private visit = 0;
	private writeRevision = 0;

	/** The panel has flushed its last draft. Ignore replies after unmount. */
	leave() {
		this.visit += 1;
		this.workerId = null;
	}

	async load(worker: Worker | null, attributes: readonly WorkerAttributeDefinition[]) {
		const visit = ++this.visit;
		const id = worker?.id ?? null;
		this.workerId = id;
		// Reset only what holds something: replacing an already-empty value would still
		// notify every reader, and a key run does this on each press.
		if (hasOpenEditors(this.open)) this.open = noEditors();
		if (hasOpenEditors(this.restored)) this.restored = noEditors();
		this.restoredAt = null;
		this.baseChanged = false;
		if (this.differences.length > 0) this.differences = [];
		this.status = 'idle';
		this.stored = false;
		this.ready = false;
		if (!worker || id === null) {
			this.ready = true;
			return;
		}
		await new Promise((resolve) => setTimeout(resolve, DRAFT_READ_SETTLE_MS));
		if (this.visit !== visit) return;
		let draft = null;
		// A write still on the way is newer than anything the core would answer.
		const pending = pendingDraftWrite(id);
		if (pending !== undefined) {
			draft = pending;
		} else {
			try {
				draft = await core.readDraft({ id });
			} catch {
				// A draft that cannot be read must not stop the record from showing.
			}
			if (this.visit !== visit) return;
		}
		if (draft) {
			// A draft left behind by a late save can repeat what the record already holds.
			const reopen = withoutSavedInput(worker, readPanelDraft(draft));
			if (hasOpenEditors(reopen)) {
				this.restored = reopen;
				this.editorRevision += 1;
				this.restoredAt = draft.updatedAt;
				this.baseChanged = draftBaseChanged(draft, worker, attributes);
				this.differences = this.baseChanged ? draftDifferences(draft, worker) : [];
				this.status = 'stored';
				this.stored = true;
			} else {
				void deleteWorkerDraft(id).catch(() => {});
			}
		}
		this.ready = true;
	}

	/** A previous save cannot describe input typed since it started. */
	markUnsaved() {
		this.writeRevision += 1;
		this.status = 'unsaved';
	}

	/** All the editors have been committed or canceled. Retire any outstanding save status. */
	markClean() {
		this.writeRevision += 1;
		this.status = 'idle';
		if (!this.stored) return;
		this.stored = false;
		this.restoredAt = null;
		if (this.workerId) void deleteWorkerDraft(this.workerId).catch(() => {});
	}

	async save(id: string, payload: WorkerDraftInput) {
		if (id !== this.workerId) return;
		const visit = this.visit;
		const revision = ++this.writeRevision;
		// Set before the reply, so closing the editors meanwhile queues the delete behind it.
		this.stored = true;
		// Typed before the stored draft was read: that one stays, as nobody has seen it yet.
		const write = this.ready ? saveWorkerDraft : addWorkerDraft;
		try {
			await write(id, payload);
		} catch {
			if (this.visit === visit && this.writeRevision === revision) this.status = 'failed';
			return;
		}
		if (this.visit === visit && this.writeRevision === revision) this.status = 'stored';
	}

	setField(field: PanelTextField, value: string | undefined) {
		if (value === undefined) delete this.open[field];
		else this.open[field] = value;
	}

	setComposer(value: PendingNoteDraft | undefined) {
		if (value === undefined) delete this.open.composer;
		else this.open.composer = value;
	}

	setNoteEdit(noteId: string, value: PendingNoteDraft | undefined) {
		if (value === undefined) delete this.open.noteEdits[noteId];
		else this.open.noteEdits[noteId] = value;
	}

	/** New Worker: the open text editors, each by the commit that adds its text to the create. */
	private pending = new SvelteSet<() => Promise<boolean>>();

	registerPending(commit: () => Promise<boolean>): () => void {
		this.pending.add(commit);
		return () => this.pending.delete(commit);
	}

	/** Answers false when a text was refused; its editor stays open with the reason. */
	async commitPending(): Promise<boolean> {
		return (await Promise.all([...this.pending].map((commit) => commit()))).every(Boolean);
	}

	/** Records the choice an open Attribute editor holds, or closes it. */
	setAttribute(attributeId: string, value: WorkerAttributeValue | undefined) {
		if (value === undefined) delete this.open.attributes[attributeId];
		else this.open.attributes[attributeId] = Array.isArray(value) ? [...value] : value;
	}

	/** "Discard them": forget the stored draft and close what it reopened. */
	async discard() {
		const id = this.workerId;
		this.visit += 1;
		// Close now. By the time the delete returns the organizer may be editing someone else.
		this.editorRevision += 1;
		this.open = noEditors();
		this.restored = noEditors();
		this.restoredAt = null;
		this.baseChanged = false;
		this.differences = [];
		this.status = 'idle';
		this.stored = false;
		if (id) {
			try {
				await deleteWorkerDraft(id);
			} catch {
				// A stale draft may return on the next open; the panel itself is already cleared.
			}
		}
	}
}

export function setPanelDraft(state: PanelDraftState): PanelDraftState {
	return setContext(KEY, state);
}

export function getPanelDraft(): PanelDraftState {
	const state = getContext<PanelDraftState | undefined>(KEY);
	if (!state) throw new Error('getPanelDraft() called outside the record panel.');
	return state;
}
