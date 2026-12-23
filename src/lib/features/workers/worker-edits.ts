/**
 * The edits that own their whole life: the write, its one refresh, its message and its Undo.
 * The table, the record panel and the bulk bar all call these, and hand the report they get
 * back to the edit model, which shows it.
 */
import { getContext, setContext } from 'svelte';
import { ApiError } from '#lib/client/api-error.ts';
import type { AssessmentOption, Worker, WorkerTextField } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { assessmentsKept, bulkCopy } from './copy.ts';
import { runBatchEdit, runSingleEdit } from './data-table/bulk-actions/bulk-actions.ts';
import type { DataTableEditReport } from './data-table/features.ts';

export type WorkerEditsHost = {
	/**
	 * Saves the Assessment and answers the value it replaced. With `expected`, it is refused
	 * with `assessment_changed` when something else is stored.
	 */
	writeAssessment: (
		workerId: string,
		assessment: AssessmentOption,
		expected?: AssessmentOption
	) => Promise<{ previousAssessment: AssessmentOption }>;
	/** Saves one of the free-text fields; the core validates it. */
	writeText: (workerId: string, field: WorkerTextField, value: string) => Promise<unknown>;
	/** Puts a Phone back as it was, even one that today's format refuses. */
	restorePhone: (workerId: string, value: string) => Promise<unknown>;
	/** Reads the Worksite again. Runs once per edit or batch, after the writes. */
	refresh: () => Promise<void>;
};

/** A text field as the organizer reads it. */
export function textFieldLabel(field: WorkerTextField): string {
	if (field === 'name') return m.workers_field_name();
	return field === 'email' ? m.workers_field_email() : m.workers_field_phone();
}

export type WorkerEdits = ReturnType<typeof createWorkerEdits>;

export function createWorkerEdits(host: WorkerEditsHost) {
	/** One Worker's change and its way back, which never writes over a later Assessment. */
	function change(workerId: string, assessment: AssessmentOption) {
		let replaced: AssessmentOption;
		return {
			workerId,
			apply: async () => {
				replaced = (await host.writeAssessment(workerId, assessment)).previousAssessment;
			},
			restore: async () => {
				try {
					await host.writeAssessment(workerId, replaced, assessment);
				} catch (error) {
					if (error instanceof ApiError && error.code === 'assessment_changed') return 'kept';
					throw error;
				}
			}
		};
	}

	return {
		/** Sets one Worker's Assessment. */
		setAssessment(
			worker: Pick<Worker, 'id' | 'name'>,
			assessment: AssessmentOption
		): Promise<DataTableEditReport> {
			const { id, name } = worker;
			return runSingleEdit({
				...change(id, assessment),
				keptMessage: () => m.workers_undo_assessment_kept({ worker: name }),
				refresh: host.refresh,
				summary: m.workers_field_saved({ worker: name, field: m.workers_field_assessment() }),
				fallback: m.workers_assessment_save_failed()
			});
		},

		/** Sets one of a Worker's text fields. Its Undo writes back the value the page held. */
		setText(
			worker: Pick<Worker, 'id' | 'name' | WorkerTextField>,
			key: WorkerTextField,
			value: string
		): Promise<DataTableEditReport> {
			const { id, name, [key]: previous } = worker;
			const field = textFieldLabel(key);
			return runSingleEdit({
				apply: async () => {
					await host.writeText(id, key, value);
				},
				restore: async () => {
					if (key === 'phone') await host.restorePhone(id, previous);
					else await host.writeText(id, key, previous);
				},
				refresh: host.refresh,
				summary: m.workers_field_saved({ worker: name, field }),
				fallback: m.workers_field_save_fallback({ field })
			});
		},

		/** Sets one Assessment across the selection. */
		setAssessmentForAll(
			workers: readonly Worker[],
			assessment: AssessmentOption
		): Promise<DataTableEditReport> {
			const copy = bulkCopy();
			return runBatchEdit(workers, (worker) => change(worker.id, assessment), {
				field: copy.assessmentField,
				fallback: copy.assessmentFailed(workers.length),
				refresh: host.refresh,
				copy,
				keptMessage: (kept, total) =>
					total === 1
						? m.workers_undo_assessment_kept({ worker: workers[0].name })
						: assessmentsKept(kept, total)
			});
		}
	};
}

const workerEditsKey = Symbol('worker-edits');

export function setWorkerEdits(edits: WorkerEdits): WorkerEdits {
	return setContext(workerEditsKey, edits);
}

/** Call it during component init, like `getEditModel()`. */
export function getWorkerEdits(): WorkerEdits {
	const edits = getContext<WorkerEdits | undefined>(workerEditsKey);
	if (!edits) throw new Error('Worker edits are unavailable: the Workers page provides them.');
	return edits;
}
