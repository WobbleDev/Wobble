/**
 * The edits that own their whole life: the write, its one refresh, its message and its Undo.
 * The table, the record panel and the bulk bar all call these, and hand the report they get
 * back to the edit model, which shows it.
 */
import { getContext, setContext } from 'svelte';
import type { EditNumber } from '#lib/client/request-json.ts';
import type { WorkerBatchChange } from '#lib/client/generated/WorkerBatchChange.ts';
import type { AssessmentOption, Worker, WorkerTextField } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { bulkCopy } from './copy.ts';
import { runBulkEdit, runSingleEdit } from './data-table/bulk-actions/bulk-actions.ts';
import type { DataTableEditReport } from './data-table/features.ts';

export type WorkerEditsHost = {
	writeAssessment: (workerId: string, assessment: AssessmentOption) => Promise<EditNumber>;
	/** Saves one of the free-text fields; the core validates it. */
	writeText: (workerId: string, field: WorkerTextField, value: string) => Promise<EditNumber>;
	/** Changes several Workers in one edit, all of them or none. */
	writeBatch: (changes: WorkerBatchChange[]) => Promise<EditNumber>;
	/** Reads the Worksite again. Runs once per edit, after the write. */
	refresh: () => Promise<void>;
};

/** A text field as the organizer reads it. */
export function textFieldLabel(field: WorkerTextField): string {
	if (field === 'name') return m.workers_field_name();
	return field === 'email' ? m.workers_field_email() : m.workers_field_phone();
}

export type WorkerEdits = ReturnType<typeof createWorkerEdits>;

export function createWorkerEdits(host: WorkerEditsHost) {
	return {
		/** Sets one Worker's Assessment. */
		setAssessment(
			worker: Pick<Worker, 'id' | 'name'>,
			assessment: AssessmentOption
		): Promise<DataTableEditReport> {
			const { id, name } = worker;
			return runSingleEdit({
				workerId: id,
				workerName: name,
				apply: () => host.writeAssessment(id, assessment),
				refresh: host.refresh,
				summary: m.workers_field_saved({ worker: name, field: m.workers_field_assessment() }),
				fallback: m.workers_assessment_save_failed()
			});
		},

		/** Sets one of a Worker's text fields. */
		setText(
			worker: Pick<Worker, 'id' | 'name'>,
			key: WorkerTextField,
			value: string
		): Promise<DataTableEditReport> {
			const { id, name } = worker;
			const field = textFieldLabel(key);
			return runSingleEdit({
				workerName: name,
				apply: () => host.writeText(id, key, value),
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
			return runBulkEdit(
				workers,
				(worker) => ({
					kind: 'edit',
					id: worker.id,
					change: { kind: 'assessment', value: assessment }
				}),
				{
					field: copy.assessmentField,
					fallback: copy.assessmentFailed(workers.length),
					saveBatch: host.writeBatch,
					refresh: host.refresh,
					copy
				}
			);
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
