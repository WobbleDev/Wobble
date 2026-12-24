/**
 * The Workers table's bulk appliers: one change, one call per selected Worker through
 * the same endpoints the Workers table cells use, and one report whose undo puts every
 * previous value back.
 *
 * The endpoints are injected rather than imported so this module can be tested
 * without a browser or a running core; `bulk-bar.svelte` wires them
 * to `#lib/client/worker-writes-api.ts` and the Active Worksite's `refresh`.
 *
 * A previous value never comes from the reloaded table, which replaces the Worker
 * objects handed in once the batch lands. It is the value those objects held, or, for
 * the Assessment, the one the core's reply to the write named.
 *
 * A batch is sequential, not atomic: a rejected call stops the loop, never runs
 * the calls behind it, and is reported as a partial result. The one reload after
 * the loop runs either way, and an Undo carries what it could not yet restore so
 * a retry never reruns a restoration that already landed.
 */
import type { Language, Worker } from '#lib/domain-vocabulary.ts';
import type { WorkerAttributeDefinition, WorkerAttributeValue } from '#lib/domain-vocabulary.ts';
import { pickAnswer } from '#lib/shared/workers/select-mode.ts';
import { heldCategoryAnswerId, heldTagAnswerIds } from '../../answers.ts';
import { ApiError } from '#lib/client/api-error.ts';
import type { EditNumber } from '#lib/client/request-json.ts';
import { undoEdit } from '#lib/client/worker-writes-api.ts';
import { m } from '#lib/paraglide/messages.js';
import type { DataTableEditReport, DataTableUndoResult } from '../features.ts';
import type { BulkCopy } from './bulk-actions-copy.ts';

export type BulkEndpoints = {
	updateLanguages: (workerId: string, languageIds: string[]) => Promise<unknown>;
	updateAttribute: (
		workerId: string,
		attributeId: string,
		value: WorkerAttributeValue
	) => Promise<unknown>;
	/** Removes a Worker outright. There is no restore endpoint to pair with it. */
	deleteWorker: (workerId: string) => Promise<void>;
	/** Reloads the Workers table once a batch has landed, rather than once per Worker. */
	refresh: () => Promise<void>;
};

/**
 * Takes one change back. Answering `'kept'` says that a later edit was found and left in place,
 * which settles that Worker: it is not a failure, and a retry does not try it again.
 */
type Restore = () => Promise<unknown>;

/** The one direction of a change and the call that takes it back. */
type Step = {
	workerId: string;
	apply: () => Promise<unknown>;
	restore: Restore;
};

/** What a finished Undo says when it left `kept` of `total` Workers alone. */
type KeptMessage = (kept: number, total: number) => string;

/** Deduplicates worker IDs while preserving original order. */
function uniqueIds(ids: readonly string[]): string[] {
	const seen = new Set<string>();
	const result: string[] = [];
	for (const id of ids) {
		if (!id || seen.has(id)) continue;
		seen.add(id);
		result.push(id);
	}
	return result;
}

/** How a set of Workers stands on one value: every one holds it, some do, or none does. */
export function bulkValueState(
	workers: readonly Worker[],
	holds: (worker: Worker) => boolean
): 'all' | 'some' | 'none' {
	if (workers.length === 0) return 'none';
	const held = workers.filter(holds).length;
	if (held === 0) return 'none';
	return held === workers.length ? 'all' : 'some';
}

/** The endpoint's own words when it threw an Error, and a plain fallback when it did not. */
function messageOf(error: unknown, fallback: string): string {
	return error instanceof Error && error.message ? error.message : fallback;
}

/** The core's stable code for a failed write (ADR-0024), so the UI can word it. */
function errorCodeOf(error: unknown): string | undefined {
	return error instanceof ApiError ? error.code : undefined;
}

/** The whole-batch summary when everything saved, and an explicit count when it did not. */
function appliedMessage(
	attribute: string,
	applied: number,
	requested: number,
	copy: BulkCopy
): string {
	return applied === requested
		? copy.saved(attribute, requested)
		: copy.savedPartial(attribute, applied, requested);
}

/** The one reload a batch does, kept separate so its failure cannot replace the apply's. */
async function reload(refresh: () => Promise<void>, fallback: string): Promise<string | null> {
	try {
		await refresh();
		return null;
	} catch (error) {
		return messageOf(error, fallback);
	}
}

/**
 * Runs the applies in order and stops at the first rejection. The reload still
 * runs, because a partial batch is exactly when the Workers table most needs to be
 * authoritative again.
 *
 * Applies alone, not steps: a deletion has no restoration to pair with them.
 */
async function runApplies(
	applies: readonly (() => Promise<unknown>)[],
	refresh: () => Promise<void>,
	fallback: string
): Promise<{ applied: number; applyError: string | null; refreshError: string | null }> {
	let applied = 0;
	let applyError: string | null = null;

	for (const apply of applies) {
		try {
			await apply();
		} catch (error) {
			applyError = messageOf(error, fallback);
			break;
		}
		// Counted only after the response, so Undo never covers an unexecuted step.
		applied += 1;
	}

	return { applied, applyError, refreshError: await reload(refresh, fallback) };
}

/**
 * Builds an Undo over items whose restorations may fail part-way. It is
 * resumable: each call keeps the items it has not restored yet, so pressing
 * Undo again retries only those.
 */
function resumableUndo<T>(
	items: readonly T[],
	restore: (item: T) => Promise<unknown>,
	refresh: () => Promise<void>,
	fallback: string,
	workerIdOf?: (item: T) => string | undefined,
	keptMessage?: KeptMessage
): () => Promise<DataTableUndoResult> {
	const remaining = [...items];
	const total = items.length;
	let kept = 0;

	return async () => {
		let restored = 0;
		let error: string | null = null;
		const restoredIds: string[] = [];

		while (remaining.length > 0) {
			const item = remaining[0];
			let outcome: unknown;
			try {
				outcome = await restore(item);
			} catch (cause) {
				error = messageOf(cause, fallback);
				break;
			}
			remaining.shift();
			if (outcome === 'kept') {
				kept += 1;
				continue;
			}
			restored += 1;
			const workerId = workerIdOf?.(item);
			if (workerId) restoredIds.push(workerId);
		}

		// Refreshed even when a restore failed: the Workers table must show what is true now.
		const refreshError = await reload(refresh, fallback);
		const uniqueRestoredIds = uniqueIds(restoredIds);
		return {
			restored,
			total,
			remaining: remaining.length,
			error,
			refreshError,
			...(kept > 0 && keptMessage ? { keptMessage: keptMessage(kept, total) } : {}),
			...(uniqueRestoredIds.length > 0 ? { restoredWorkerIds: uniqueRestoredIds } : {})
		};
	};
}

/** One Worker's change: the write and the reload. Its Undo is the core's, by edit number. */
export type SingleEdit = {
	/** Optional worker ID so post-refresh highlights and Undo returns can target the exact row. */
	workerId?: string;
	/** Names the Worker when an Undo finds a newer value and leaves it. */
	workerName: string;
	/** Saves, and answers the edit's number; nothing when the change cannot be taken back. */
	apply: () => Promise<EditNumber | void>;
	/** Runs after an Undo that put the change back. */
	onUndone?: () => void;
	/** Reloads the Workers table. Run after the write, never as part of it. */
	refresh: () => Promise<void>;
	/** The report's message once the write has landed. */
	summary: string;
	/** The error text when the write rejects with something that is not an Error. */
	fallback: string;
};

/**
 * The Undo of one saved edit. It reloads the Workers table whether or not the change went
 * back, and says so when something newer was left as it is.
 */
export function singleEditUndo(
	number: number,
	edit: Pick<SingleEdit, 'workerId' | 'workerName' | 'onUndone' | 'refresh' | 'fallback'>
): () => Promise<DataTableUndoResult> {
	const { refresh, workerId, workerName, onUndone } = edit;
	// The core no longer remembers the edit, so trying again could not work.
	let expired = false;
	return resumableUndo(
		[number],
		async (saved) => {
			try {
				if ((await undoEdit(saved)).kept > 0) return 'kept';
			} catch (error) {
				if (errorCodeOf(error) !== 'undo_expired') throw error;
				expired = true;
				return 'kept';
			}
			onUndone?.();
		},
		refresh,
		edit.fallback,
		workerId ? () => workerId : undefined,
		() => (expired ? m.workers_change_undo_expired() : m.workers_undo_kept({ worker: workerName }))
	);
}

/**
 * Runs one Worker's change and reports it. Whether it persisted is decided by
 * the write alone: a reload that fails afterwards is reported as a reload
 * failure, with a retry that only reloads, and the Undo for what landed.
 */
export async function runSingleEdit(edit: SingleEdit): Promise<DataTableEditReport> {
	let number: EditNumber | void;
	try {
		number = await edit.apply();
	} catch (error) {
		return {
			message: edit.fallback,
			error: messageOf(error, edit.fallback),
			errorCode: errorCodeOf(error)
		};
	}

	const refreshError = await reload(edit.refresh, edit.fallback);
	const { refresh, workerId } = edit;
	const undo = typeof number === 'number' ? singleEditUndo(number, edit) : undefined;

	return {
		message: edit.summary,
		...(workerId ? { changedWorkerIds: [workerId] } : {}),
		...(refreshError ? { refreshError, retryRefresh: () => refresh() } : {}),
		...(undo
			? {
					undo: async () => {
						const result = await undo();
						// A restore that landed but could not be shown still needs a reload-only retry.
						return result.refreshError ? { ...result, retryRefresh: () => refresh() } : result;
					}
				}
			: {})
	};
}

/**
 * Runs one change for every Worker and hands back the report for it. Both
 * directions are built before the first call. What a restore puts back is the
 * value the Workers table held when the operator pressed the control, or, for the
 * Assessment, the one the core's reply to the write named.
 */
export async function runBatchEdit(
	workers: readonly Worker[],
	change: (worker: Worker) => Step,
	options: {
		field: string;
		fallback: string;
		refresh: () => Promise<void>;
		copy: BulkCopy;
		/** Required when a `restore` can answer `'kept'`. */
		keptMessage?: KeptMessage;
	}
): Promise<DataTableEditReport> {
	const { field, fallback, refresh, copy, keptMessage } = options;
	const steps = workers.map(change);
	const { applied, applyError, refreshError } = await runApplies(
		steps.map((step) => step.apply),
		refresh,
		fallback
	);
	// Only the steps that ran have a previous value worth putting back.
	const done = steps.slice(0, applied);
	const changedWorkerIds = uniqueIds(done.map((step) => step.workerId));

	return {
		...(applyError ? { error: applyError } : {}),
		...(refreshError ? { refreshError, retryRefresh: () => refresh() } : {}),
		...(changedWorkerIds.length > 0 ? { changedWorkerIds } : {}),
		message:
			applied === 0 && applyError ? fallback : appliedMessage(field, applied, workers.length, copy),
		// Nothing landed, so there is nothing to take back.
		...(done.length > 0
			? {
					undo: resumableUndo(
						done,
						(step) => step.restore(),
						refresh,
						fallback,
						(step) => step.workerId,
						keptMessage
					)
				}
			: {})
	};
}

export function createBulkActions(endpoints: BulkEndpoints, copy: BulkCopy) {
	const batch = (
		workers: readonly Worker[],
		change: (worker: Worker) => Step,
		field: string,
		fallback: string
	) => runBatchEdit(workers, change, { field, fallback, refresh: endpoints.refresh, copy });

	return {
		/** Adds one Language to every selected Worker. */
		addLanguage(workers: readonly Worker[], language: Language): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () =>
						endpoints.updateLanguages(worker.id, [...new Set([...worker.languages, language.id])]),
					restore: () => endpoints.updateLanguages(worker.id, [...worker.languages])
				}),
				copy.languagesField,
				copy.languagesFailed(workers.length)
			);
		},

		/** Takes one Language off every selected Worker. */
		removeLanguage(workers: readonly Worker[], language: Language): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () =>
						endpoints.updateLanguages(
							worker.id,
							worker.languages.filter((id) => id !== language.id)
						),
					restore: () => endpoints.updateLanguages(worker.id, [...worker.languages])
				}),
				copy.languagesField,
				copy.languagesFailed(workers.length)
			);
		},

		/** Sets the one answer a Category holds across the selection, by answer id; `''` is None. */
		setCategoryValue(
			workers: readonly Worker[],
			attribute: WorkerAttributeDefinition,
			answerId: string
		): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () => endpoints.updateAttribute(worker.id, attribute.id, answerId),
					restore: () =>
						endpoints.updateAttribute(
							worker.id,
							attribute.id,
							heldCategoryAnswerId(worker, attribute)
						)
				}),
				attribute.name,
				copy.setFailed(attribute.name, workers.length)
			);
		},

		/** Adds one Tag, by answer id, to every selected Worker that does not already hold it. */
		addTag(
			workers: readonly Worker[],
			attribute: WorkerAttributeDefinition,
			answerId: string
		): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () => {
						const held = heldTagAnswerIds(worker, attribute);
						return endpoints.updateAttribute(
							worker.id,
							attribute.id,
							held.includes(answerId) ? held : pickAnswer(attribute, held, answerId)
						);
					},
					restore: () =>
						endpoints.updateAttribute(worker.id, attribute.id, heldTagAnswerIds(worker, attribute))
				}),
				attribute.name,
				copy.changeFailed(attribute.name, workers.length)
			);
		},

		/** Clears every Tag on the selection. */
		clearTags(
			workers: readonly Worker[],
			attribute: WorkerAttributeDefinition
		): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () => endpoints.updateAttribute(worker.id, attribute.id, []),
					restore: () =>
						endpoints.updateAttribute(worker.id, attribute.id, heldTagAnswerIds(worker, attribute))
				}),
				attribute.name,
				copy.changeFailed(attribute.name, workers.length)
			);
		},

		/** Takes one Tag, by answer id, off every selected Worker that holds it. */
		removeTag(
			workers: readonly Worker[],
			attribute: WorkerAttributeDefinition,
			answerId: string
		): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () =>
						endpoints.updateAttribute(
							worker.id,
							attribute.id,
							heldTagAnswerIds(worker, attribute).filter((id) => id !== answerId)
						),
					restore: () =>
						endpoints.updateAttribute(worker.id, attribute.id, heldTagAnswerIds(worker, attribute))
				}),
				attribute.name,
				copy.changeFailed(attribute.name, workers.length)
			);
		},

		/**
		 * Deletes the selection and reports it as done. There is deliberately no
		 * Undo: the core has no restore endpoint, and recreating a Worker would not
		 * put it back — a delete loses the id, and with it every Relationship that
		 * pointed at it, whether or not the other end survived.
		 *
		 * A batch that stops part-way is reported the same way, with the count of
		 * what actually went; the records it deleted are not offered for recovery.
		 */
		async deleteWorkers(workers: readonly Worker[]): Promise<DataTableEditReport> {
			const fallback = copy.deleteFailed(workers.length);
			const { applied, applyError, refreshError } = await runApplies(
				workers.map((worker) => () => endpoints.deleteWorker(worker.id)),
				endpoints.refresh,
				fallback
			);

			return {
				message:
					applied === workers.length
						? copy.deleted(workers.length)
						: copy.deletedPartial(applied, workers.length),
				...(applyError ? { error: applyError } : {}),
				...(refreshError ? { refreshError, retryRefresh: () => endpoints.refresh() } : {})
			};
		}
	};
}
