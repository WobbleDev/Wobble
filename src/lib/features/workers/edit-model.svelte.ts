/**
 * The Workers view's edit model. Every saved change, whether a cell, a bulk
 * edit or a form, reports its message here with the request that takes it back,
 * and the status line in the table card's footer shows the latest one.
 *
 * It also holds the draft registry: an open panel editor registers its commit
 * here, so the view flushes what is being typed before the selection changes or
 * a bulk edit starts, instead of dropping it.
 */
import { getContext, setContext } from 'svelte';
import { SvelteSet } from 'svelte/reactivity';
import type { DataTableEditReport } from '#lib/features/workers/data-table/features.ts';
import { m } from '#lib/paraglide/messages.js';
import { EDIT_STATUS_MS } from './edit-status.ts';

export const SAVED_STATUS_MS = 1600;
export const INFO_STATUS_MS = 4000;

export type SaveFeedbackState = 'unsaved' | 'saving' | 'saved' | 'failed';

export type Status = {
	message: string;
	state: SaveFeedbackState;
	/** Answers what to say instead of "Undone" when later edits were left in place. */
	undo: (() => Promise<string | void>) | null;
	retryRefresh: (() => Promise<void>) | null;
	/** When an edited worker is sorted offscreen, offers an explicit reveal action. */
	showEditedWorker?: (() => void) | null;
	/** Count of changed/restored workers currently hidden by active filters. */
	outsideFiltersCount?: number;
};

/**
 * An open editor's way to save what has been typed. It resolves `true` once the
 * draft is saved (or there was nothing to save) and `false` when the write was
 * refused, in which case the editor stays open with its own message.
 */
export type DraftCommit = () => Promise<boolean>;

const editModelContextKey = Symbol('edit-model');

/**
 * The Workers view's edit model, from any component under the layout. Call it
 * during component init, never inside a handler: there is no context to read
 * there, and a missing model used to fail silently.
 */
export function getEditModel(): EditModel {
	const model = getContext<EditModel | undefined>(editModelContextKey);
	if (!model) {
		throw new Error(
			'getEditModel() found no edit model: call it during component init, under the layout that runs setEditModel().'
		);
	}
	return model;
}

export function setEditModel(): EditModel {
	return setContext(editModelContextKey, new EditModel());
}

export class EditModel {
	status = $state<Status | null>(null);
	/** Why the last Undo did not complete, in plain words; empty otherwise. */
	error = $state('');
	undoPending = $state(false);
	refreshPending = $state(false);
	/** Bumped by the top bar's New Worker; the Workers table answers each bump once. */
	newWorkerRequests = $state(0);

	requestNewWorker() {
		this.newWorkerRequests += 1;
	}

	#timer: ReturnType<typeof setTimeout> | undefined;
	/** Monotonic operation identity so an old timer can never clear a newer message. */
	#statusId = 0;
	/** Monotonic generation bumped on dispose so stale callbacks after a Worksite change are dropped. */
	#generation = 0;
	/** The open editors, by the commit that saves what they hold. */
	#drafts = new SvelteSet<DraftCommit>();
	/** Handler registered by the Workers table to confirm changed/restored rows after refresh. */
	#onWorkersConfirmed:
		| ((
				workerIds: readonly string[],
				options?: { isUndo?: boolean }
		  ) => {
				outsideFiltersCount: number;
				showEditedWorker: (() => void) | null;
		  })
		| null = null;
	/** Worker IDs waiting for a failed refresh to succeed before highlighting. */
	#deferredWorkerIds: readonly string[] = [];
	#deferredIsUndo = false;

	/** Registers the active table's confirmation handler; returns its disposer. */
	setWorkersConfirmedHandler(
		handler:
			| ((
					workerIds: readonly string[],
					options?: { isUndo?: boolean }
			  ) => {
					outsideFiltersCount: number;
					showEditedWorker: (() => void) | null;
			  })
			| null
	): () => void {
		this.#onWorkersConfirmed = handler;
		return () => {
			if (this.#onWorkersConfirmed === handler) this.#onWorkersConfirmed = null;
		};
	}

	#applyConfirmedWorkers(workerIds: readonly string[], isUndo = false) {
		if (!this.#onWorkersConfirmed || workerIds.length === 0) {
			return { outsideFiltersCount: 0, showEditedWorker: null };
		}
		return this.#onWorkersConfirmed(workerIds, { isUndo });
	}

	/**
	 * Registers an open editor's commit and answers the function that takes it
	 * back off the registry. An editor registers while it is open, so its typing
	 * is flushed before the selection changes rather than thrown away.
	 */
	registerDraft(commit: DraftCommit): () => void {
		this.#drafts.add(commit);
		return () => {
			this.#drafts.delete(commit);
		};
	}

	/**
	 * Saves everything being typed. Answers `true` once nothing is left open, and
	 * `false` when an editor refused: its write did not land, it stays open with
	 * its own message, and the caller must not move the organizer off it.
	 */
	async flushDrafts(): Promise<boolean> {
		let flushed = true;

		// A snapshot, because a commit that lands unregisters itself as it closes.
		for (const commit of [...this.#drafts]) {
			// A commit that threw saved nothing, so it counts as refused too.
			const saved = await commit().catch(() => false);
			if (!saved) flushed = false;
		}

		return flushed;
	}

	/** Shows a message; it replaces any earlier transient status and restarts the clock.
	 *  An existing inline error survives unrelated successes until its own resolution
	 *  or explicit dismissal. */
	setStatus(
		message: string,
		undo?: () => Promise<string | void>,
		options: {
			state?: SaveFeedbackState;
			retryRefresh?: (() => Promise<void>) | null;
			lifetimeMs?: number;
			showEditedWorker?: (() => void) | null;
			outsideFiltersCount?: number;
		} = {}
	) {
		const nextState = options.state ?? 'saved';
		this.#statusId += 1;
		this.status = {
			message,
			state: nextState,
			undo: undo ?? null,
			retryRefresh: options.retryRefresh ?? null,
			showEditedWorker: options.showEditedWorker ?? null,
			outsideFiltersCount: options.outsideFiltersCount ?? 0
		};
		clearTimeout(this.#timer);
		if (nextState === 'failed') return;
		const lifetimeMs = options.lifetimeMs ?? (undo ? EDIT_STATUS_MS : INFO_STATUS_MS);
		this.#restartTimer(this.#statusId, lifetimeMs);
	}

	/** Explicitly dismisses an inline error without clearing any draft or pending decision. */
	dismissError() {
		this.error = '';
		if (this.status?.state === 'failed' && !this.status.undo && !this.status.retryRefresh) {
			this.status = null;
		}
	}

	/** Shows a failed write: no Undo, stays inline until resolved or replaced. */
	fail(message: string) {
		this.error = '';
		this.setStatus(message, undefined, { state: 'failed' });
	}

	/**
	 * Shows a finished edit as the table reports it. The report's undo may
	 * stop part-way; that surfaces as a failed Undo, and pressing it again
	 * retries what is left.
	 */
	report(report: DataTableEditReport) {
		const { undo, changedWorkerIds } = report;
		const failed = Boolean(report.error || report.refreshError);
		const generation = this.#generation;
		let returnInfo: { outsideFiltersCount: number; showEditedWorker: (() => void) | null } = {
			outsideFiltersCount: 0,
			showEditedWorker: null
		};

		if (report.refreshError) {
			this.#deferredWorkerIds = changedWorkerIds ?? [];
			this.#deferredIsUndo = false;
		} else if (changedWorkerIds?.length) {
			this.#deferredWorkerIds = [];
			returnInfo = this.#applyConfirmedWorkers(changedWorkerIds, false);
		} else {
			this.#deferredWorkerIds = [];
		}

		this.error = report.error
			? m.workers_status_partial_save()
			: report.refreshError
				? m.workers_status_refresh_failed()
				: '';
		this.setStatus(
			report.message,
			undo &&
				(async () => {
					const result = await undo();
					if (generation !== this.#generation) return;
					if (result.restoredWorkerIds?.length) {
						if (result.refreshError) {
							this.#deferredWorkerIds = result.restoredWorkerIds;
							this.#deferredIsUndo = true;
						} else {
							this.#deferredWorkerIds = [];
							this.#applyConfirmedWorkers(result.restoredWorkerIds, true);
						}
					}
					if (result.error || result.refreshError || result.remaining > 0) {
						throw new Error(result.error ?? result.refreshError ?? m.workers_status_undo_stopped());
					}
					return result.keptMessage;
				}),
			{
				state: failed ? 'failed' : 'saved',
				retryRefresh: !report.error && report.refreshError ? (report.retryRefresh ?? null) : null,
				showEditedWorker: returnInfo.showEditedWorker,
				outsideFiltersCount: returnInfo.outsideFiltersCount
			}
		);
	}

	/** Retries only the failed refresh after a completed write. */
	async retryRefresh() {
		const shown = this.status;
		const refresh = shown?.retryRefresh;
		if (!shown || !refresh || this.refreshPending || this.undoPending) return;
		const generation = this.#generation;

		this.refreshPending = true;
		clearTimeout(this.#timer);
		try {
			await refresh();
			if (generation !== this.#generation) return;
			if (this.status === shown) {
				const pending = this.#deferredWorkerIds;
				const isUndo = this.#deferredIsUndo;
				this.#deferredWorkerIds = [];
				const returnInfo = this.#applyConfirmedWorkers(pending, isUndo);
				this.error = '';
				this.#statusId += 1;
				this.status = {
					...shown,
					state: 'saved',
					retryRefresh: null,
					showEditedWorker: returnInfo.showEditedWorker,
					outsideFiltersCount: returnInfo.outsideFiltersCount
				};
				this.#restartTimer(this.#statusId, SAVED_STATUS_MS);
			}
		} catch {
			if (generation === this.#generation && this.status === shown) {
				this.error = m.workers_status_refresh_failed();
			}
		} finally {
			this.refreshPending = false;
		}
	}

	/** Runs the inverse of the visible message, then reports "Undone". */
	async undo() {
		const shown = this.status;
		const inverse = shown?.undo;
		if (!shown || !inverse || this.undoPending) return;
		const generation = this.#generation;

		this.undoPending = true;
		clearTimeout(this.#timer);
		try {
			const keptMessage = await inverse();
			if (generation !== this.#generation) return;
			// A newer message replaced this one while Undo ran; leave it alone.
			if (this.status === shown) {
				this.error = '';
				if (keptMessage) this.fail(keptMessage);
				else this.setStatus(m.workers_status_undone());
			}
		} catch {
			if (generation === this.#generation && this.status === shown) {
				this.error = m.workers_status_undo_failed();
			}
		} finally {
			this.undoPending = false;
		}
	}

	dispose() {
		this.#generation += 1;
		this.#statusId += 1;
		this.#deferredWorkerIds = [];
		this.#deferredIsUndo = false;
		clearTimeout(this.#timer);
		this.status = null;
		this.error = '';
	}

	#restartTimer(id: number, durationMs: number) {
		clearTimeout(this.#timer);
		this.#timer = setTimeout(() => {
			if (id !== this.#statusId) return;
			// Nothing disappears under a running Undo, refresh retry, or active error.
			if (this.undoPending || this.refreshPending || this.error) return;
			this.status = null;
		}, durationMs);
	}
}
