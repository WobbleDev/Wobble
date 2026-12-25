/**
 * The Workers table's edit reports: one write, one reload and one Undo, which the core runs by
 * the edit's number. A bulk change is one write for the whole selection, saved for every Worker
 * or for none.
 *
 * The endpoints are injected rather than imported so this module can be tested
 * without a browser or a running core; `bulk-bar.svelte` wires them
 * to `core.changeWorkers` and the Active Worksite's `refresh`.
 */
import type { Language, Worker } from '#lib/domain-vocabulary.ts';
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { pickAnswer } from '#lib/shared/workers/select-mode.ts';
import { heldTagAnswerIds } from '../../answers.ts';
import { ApiError } from '#lib/client/api-error.ts';
import type { EditNumber } from '#lib/client/request-json.ts';
import { core } from '#lib/client/generated/core.ts';
import type { WorkerBatchChange } from '#lib/client/generated/WorkerBatchChange.ts';
import { m } from '#lib/paraglide/messages.js';
import type { DataTableEditReport, DataTableUndoResult } from '../features.ts';
import type { BulkCopy } from './bulk-actions-copy.ts';

export type BulkEndpoints = {
	/** Changes several Workers in one edit, all of them or none. */
	saveBatch: (changes: WorkerBatchChange[]) => Promise<EditNumber | void>;
	/** Reloads the Workers table once the write has landed. */
	refresh: () => Promise<void>;
};

/** One write and the reload after it. Its Undo is the core's, by edit number. */
type Edit = {
	/** The Workers it changes, so their rows can be confirmed after the write and an Undo. */
	workerIds: readonly string[];
	/** A deletion: the rows are gone after the write and back after its Undo. */
	removes?: boolean;
	/** Saves, and answers the edit's number; nothing when the change cannot be taken back. */
	apply: () => Promise<EditNumber | void>;
	/** Reloads the Workers table. Run after the write, never as part of it. */
	refresh: () => Promise<void>;
	/** The report's message once the write has landed. */
	summary: string;
	/** The message when the write fails, and the error text when it throws no Error. */
	fallback: string;
	/** What an Undo says when it left `kept` Workers as they are for something newer. */
	keptMessage?: (restored: number, kept: number) => string;
	/** Runs after an Undo that put everything back. */
	onUndone?: () => void;
	/** Reloads after a refusal too: one Worker who is gone refuses the whole selection. */
	reloadIfRefused?: boolean;
};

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

/** The reload, kept separate so its failure cannot replace the write's. */
async function reload(refresh: () => Promise<void>, fallback: string): Promise<string | null> {
	try {
		await refresh();
		return null;
	} catch (error) {
		return messageOf(error, fallback);
	}
}

/**
 * The Undo of one saved edit. It reloads the Workers table whether or not the change went
 * back, and says so when something newer was left as it is.
 */
function editUndo(
	number: number,
	edit: Pick<Edit, 'workerIds' | 'refresh' | 'fallback' | 'keptMessage' | 'onUndone'>
): () => Promise<DataTableUndoResult> {
	/** Set once the core has answered, so pressing Undo again only reloads. */
	let answer: { total: number; keptMessage?: string } | undefined;

	return async () => {
		let restored = 0;
		let error: string | null = null;
		let restoredWorkerIds: readonly string[] | undefined;

		if (!answer) {
			try {
				const done = await core.undo({ edit: number });
				restored = done.restored;
				answer = { total: done.restored + done.kept };
				if (done.kept > 0) {
					answer.keptMessage = edit.keptMessage?.(done.restored, done.kept);
				} else {
					// The core counts the Workers but does not name them, so rows are
					// confirmed only when every one went back.
					restoredWorkerIds = edit.workerIds;
					edit.onUndone?.();
				}
			} catch (cause) {
				// The core no longer remembers the edit, so trying again could not work.
				if (errorCodeOf(cause) === 'undo_expired') {
					answer = { total: 1, keptMessage: m.workers_change_undo_expired() };
				} else {
					error = messageOf(cause, edit.fallback);
				}
			}
		}

		// Refreshed even when the Undo failed: the Workers table must show what is true now.
		const refreshError = await reload(edit.refresh, edit.fallback);
		return {
			restored,
			total: answer?.total ?? 1,
			remaining: answer ? 0 : 1,
			error,
			refreshError,
			...(answer?.keptMessage ? { keptMessage: answer.keptMessage } : {}),
			...(restoredWorkerIds?.length ? { restoredWorkerIds } : {})
		};
	};
}

/**
 * Runs one edit and reports it. Whether it persisted is decided by the write alone: a reload
 * that fails afterwards is reported as a reload failure, with a retry that only reloads, and
 * the Undo for what landed.
 */
async function runEdit(edit: Edit): Promise<DataTableEditReport> {
	let number: EditNumber | void;
	try {
		number = await edit.apply();
	} catch (error) {
		if (edit.reloadIfRefused) await reload(edit.refresh, edit.fallback);
		return {
			message: edit.fallback,
			error: messageOf(error, edit.fallback),
			errorCode: errorCodeOf(error)
		};
	}

	const refreshError = await reload(edit.refresh, edit.fallback);
	const { refresh, workerIds } = edit;
	const undo = typeof number === 'number' ? editUndo(number, edit) : undefined;

	return {
		message: edit.summary,
		...(workerIds.length > 0 && !edit.removes ? { changedWorkerIds: workerIds } : {}),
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

/** One Worker's change. */
export type SingleEdit = Pick<
	Edit,
	'apply' | 'refresh' | 'summary' | 'fallback' | 'onUndone' | 'removes'
> & {
	/** Optional worker ID so post-refresh highlights and Undo returns can target the exact row. */
	workerId?: string;
	/** Names the Worker when an Undo finds a newer value and leaves it. */
	workerName: string;
};

function forOneWorker({
	workerId,
	workerName,
	removes
}: Pick<SingleEdit, 'workerId' | 'workerName' | 'removes'>) {
	return {
		workerIds: workerId ? [workerId] : [],
		keptMessage: () =>
			removes
				? m.workers_undo_delete_kept({ worker: workerName })
				: m.workers_undo_kept({ worker: workerName })
	};
}

/** The Undo of a saved edit that was reported some other way, as a new Worker is. */
export function singleEditUndo(
	number: number,
	edit: Pick<SingleEdit, 'workerId' | 'workerName' | 'refresh' | 'fallback' | 'onUndone'>
): () => Promise<DataTableUndoResult> {
	return editUndo(number, { ...edit, ...forOneWorker(edit) });
}

/** Runs one Worker's change and reports it. */
export function runSingleEdit(edit: SingleEdit): Promise<DataTableEditReport> {
	return runEdit({ ...edit, ...forOneWorker(edit) });
}

/** Runs one change for every Worker, as one edit, and reports it. */
export function runBulkEdit(
	workers: readonly Worker[],
	change: (worker: Worker) => WorkerBatchChange,
	options: {
		field: string;
		fallback: string;
		saveBatch: BulkEndpoints['saveBatch'];
		refresh: () => Promise<void>;
		copy: BulkCopy;
	}
): Promise<DataTableEditReport> {
	const { field, fallback, saveBatch, refresh, copy } = options;
	return runEdit({
		workerIds: workers.map((worker) => worker.id),
		apply: () => saveBatch(workers.map(change)),
		refresh,
		reloadIfRefused: true,
		summary: copy.saved(field, workers.length),
		fallback,
		keptMessage: (restored, kept) =>
			workers.length === 1
				? m.workers_undo_kept({ worker: workers[0].name })
				: copy.changesKept(restored, kept)
	});
}

export function createBulkActions(endpoints: BulkEndpoints, copy: BulkCopy) {
	const batch = (
		workers: readonly Worker[],
		change: (worker: Worker) => WorkerBatchChange,
		field: string,
		fallback: string
	) => runBulkEdit(workers, change, { ...endpoints, field, fallback, copy });

	return {
		/** Adds one Language to every selected Worker. */
		addLanguage(workers: readonly Worker[], language: Language): Promise<DataTableEditReport> {
			return batch(
				workers,
				(worker) => ({
					kind: 'edit',
					id: worker.id,
					change: { kind: 'languages', value: [...new Set([...worker.languages, language.id])] }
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
					kind: 'edit',
					id: worker.id,
					change: {
						kind: 'languages',
						value: worker.languages.filter((id) => id !== language.id)
					}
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
					kind: 'edit',
					id: worker.id,
					change: { kind: 'attribute', attributeId: attribute.id, value: answerId }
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
				(worker) => {
					const held = heldTagAnswerIds(worker, attribute);
					return {
						kind: 'edit',
						id: worker.id,
						change: {
							kind: 'attribute',
							attributeId: attribute.id,
							value: held.includes(answerId) ? held : pickAnswer(attribute, held, answerId)
						}
					};
				},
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
					kind: 'edit',
					id: worker.id,
					change: { kind: 'attribute', attributeId: attribute.id, value: [] }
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
					kind: 'edit',
					id: worker.id,
					change: {
						kind: 'attribute',
						attributeId: attribute.id,
						value: heldTagAnswerIds(worker, attribute).filter((id) => id !== answerId)
					}
				}),
				attribute.name,
				copy.changeFailed(attribute.name, workers.length)
			);
		},

		/** Deletes the selection, all of it or none. */
		deleteWorkers(workers: readonly Worker[]): Promise<DataTableEditReport> {
			return runEdit({
				workerIds: workers.map((worker) => worker.id),
				removes: true,
				apply: () =>
					endpoints.saveBatch(workers.map((worker) => ({ kind: 'delete', id: worker.id }))),
				refresh: endpoints.refresh,
				reloadIfRefused: true,
				summary: copy.deleted(workers.length),
				fallback: copy.deleteFailed(workers.length),
				keptMessage: (restored, kept) =>
					workers.length === 1
						? m.workers_undo_delete_kept({ worker: workers[0].name })
						: m.workers_undo_deletes_kept({ restored, total: restored + kept })
			});
		}
	};
}
