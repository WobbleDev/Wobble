/**
 * The edits that own their whole life: the write, its one refresh, its message and its Undo.
 * The table, the record panel and the bulk bar all call these, and hand the report they get
 * back to the edit model, which shows it.
 */
import { getContext, setContext } from 'svelte';
import type { AssessmentOption, Worker } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { bulkCopy } from './copy.ts';
import { runBatchEdit, runSingleEdit } from './data-table/bulk-actions/bulk-actions.ts';
import type { DataTableEditReport } from './data-table/features.ts';

export type WorkerEditsHost = {
	/** Saves the Assessment and answers the stored Worker. */
	writeAssessment: (workerId: string, assessment: AssessmentOption) => Promise<Worker>;
	/** Reads the Worksite again. Runs once per edit or batch, after the writes. */
	refresh: () => Promise<void>;
};

export type WorkerEdits = ReturnType<typeof createWorkerEdits>;

export function createWorkerEdits(host: WorkerEditsHost) {
	const write = async (workerId: string, assessment: AssessmentOption) => {
		await host.writeAssessment(workerId, assessment);
	};

	return {
		/** Sets one Worker's Assessment. The Worker is the one shown when the choice was made. */
		setAssessment(
			worker: Pick<Worker, 'id' | 'name' | 'assessment'>,
			assessment: AssessmentOption
		): Promise<DataTableEditReport> {
			const { id, name, assessment: previous } = worker;
			return runSingleEdit({
				workerId: id,
				apply: () => write(id, assessment),
				restore: () => write(id, previous),
				refresh: host.refresh,
				summary: m.workers_field_saved({ worker: name, field: m.workers_field_assessment() }),
				fallback: m.workers_assessment_save_failed()
			});
		},

		/** Sets one Assessment across the selection. */
		setAssessmentForAll(
			workers: readonly Worker[],
			assessment: AssessmentOption
		): Promise<DataTableEditReport> {
			const copy = bulkCopy();
			return runBatchEdit(
				workers,
				(worker) => ({
					workerId: worker.id,
					apply: () => write(worker.id, assessment),
					restore: () => write(worker.id, worker.assessment)
				}),
				{
					field: copy.assessmentField,
					fallback: copy.assessmentFailed(workers.length),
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
