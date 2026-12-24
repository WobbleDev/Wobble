import type { WorkerReply } from '#lib/client/generated/WorkerReply.ts';
import type {
	AssessmentOption,
	Worker,
	WorkerAttributeValue,
	WorkerAttributeValues,
	WorkerImportContact,
	WorkerNoteEdit,
	WorkerNoteInput,
	WorkerTextField
} from '#lib/domain-vocabulary.ts';
import { decodeImportResult, type ImportResult } from './api-decode.ts';
import { jsonInit, requestEdit, requestJson, type EditNumber } from './request-json.ts';

/** Sends one Worker patch and answers the edit's number; no caller reads the reply body. */
async function patchWorker(
	workerId: string,
	payload: unknown,
	fallbackMessage: (status: number) => string
): Promise<EditNumber> {
	const { edit } = await requestEdit(
		`/api/workers/${encodeURIComponent(workerId)}`,
		jsonInit('PATCH', payload),
		fallbackMessage
	);
	return edit;
}

/** Puts back what one edit changed. `kept` counts what was left alone for something newer. */
export function undoEdit(edit: number): Promise<{ restored: number; kept: number }> {
	return requestJson(
		'/api/undo',
		jsonInit('POST', { edit }),
		(status) => `Could not undo that change (HTTP ${status}).`,
		(value) => value as { restored: number; kept: number }
	);
}

export function updateWorkerAttribute(
	workerId: string,
	attributeId: string,
	value: WorkerAttributeValue
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ attributeId, value },
		(status) => `Could not save attribute (HTTP ${status}).`
	);
}

export function updateWorkerAssessment(
	workerId: string,
	assessment: AssessmentOption
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'assessment', value: assessment },
		(status) => `Could not save assessment (HTTP ${status}).`
	);
}

/** One Worker's part of a bulk change: the Worker's id with a patch, or with `delete`. */
export type WorkerBatchEntry = { id: string } & (
	| { delete: true }
	| { field: 'assessment'; value: AssessmentOption }
	| { field: 'languages'; value: string[] }
	| { attributeId: string; value: WorkerAttributeValue }
);

/** Changes several Workers in one edit, all of them or none, and answers its number. */
export async function saveWorkerBatch(patches: WorkerBatchEntry[]): Promise<EditNumber> {
	const { edit } = await requestEdit(
		'/api/workers/batch',
		jsonInit('POST', { patches }),
		(status) => `Could not save the change (HTTP ${status}).`
	);
	return edit;
}

/** Writes one of the Worker's free-text fields. The core validates the value. */
export function updateWorkerField(
	workerId: string,
	field: WorkerTextField,
	value: string
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field, value },
		(status) => `Could not save the ${field} (HTTP ${status}).`
	);
}

/**
 * Adds one Note to the Worker. The core mints the Note's id and `timestamp`, so only the
 * text is sent.
 */
export function addWorkerNote(workerId: string, note: WorkerNoteInput): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'notes', action: 'add', value: note },
		(status) => `Could not add the Note (HTTP ${status}).`
	);
}

/** Rewrites one Note's text in place. */
export function editWorkerNote(workerId: string, edit: WorkerNoteEdit): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'notes', action: 'edit', value: edit },
		(status) => `Could not save the Note (HTTP ${status}).`
	);
}

/** Takes one Note off the Worker by id. */
export function deleteWorkerNote(workerId: string, noteId: string): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'notes', action: 'delete', value: { id: noteId } },
		(status) => `Could not delete the Note (HTTP ${status}).`
	);
}

/**
 * Adds one Relationship pair. The pair is symmetric, so either Worker may be the one named;
 * the core normalizes it.
 */
export function addWorkerRelationship(
	workerId: string,
	otherWorkerId: string
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'relationships', action: 'add', value: { id: otherWorkerId } },
		(status) => `Could not add the Relationship (HTTP ${status}).`
	);
}

/** Removes one Relationship pair. */
export function removeWorkerRelationship(
	workerId: string,
	otherWorkerId: string
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'relationships', action: 'remove', value: { id: otherWorkerId } },
		(status) => `Could not remove the Relationship (HTTP ${status}).`
	);
}

/** Links one worksite Agitation to this Worker. */
export function assignWorkerAgitation(workerId: string, agitationId: string): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'agitations', action: 'assign', value: { id: agitationId } },
		(status) => `Could not add the Agitation (HTTP ${status}).`
	);
}

/**
 * Unlinks one Agitation from this Worker only; the worksite's Agitation and every
 * other Worker's assignment stay (ADR-0004).
 */
export function unassignWorkerAgitation(
	workerId: string,
	agitationId: string
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'agitations', action: 'unassign', value: { id: agitationId } },
		(status) => `Could not remove the Agitation (HTTP ${status}).`
	);
}

export async function deleteWorker(workerId: string): Promise<EditNumber> {
	const { edit } = await requestEdit(
		`/api/workers/${encodeURIComponent(workerId)}`,
		{ method: 'DELETE' },
		(status) => `Could not delete worker (HTTP ${status}).`
	);
	return edit;
}

/**
 * Creates one Worker with the Attributes chosen in the New Worker panel. The body
 * is the whole-record update shape the core already accepts, with empty contact
 * fields and no Notes, Relationships, Agitations or Languages yet. Answers the Worker
 * with the edit's number, which Undo takes.
 */
export async function createWorker(
	name: string,
	attributes: WorkerAttributeValues
): Promise<{ worker: Worker; edit: EditNumber }> {
	const { body, edit } = await requestEdit(
		'/api/workers',
		jsonInit('POST', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes,
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		}),
		(status) => `Could not add worker (HTTP ${status}).`
	);
	return { worker: (body as WorkerReply).worker, edit };
}

export function updateWorkerLanguages(
	workerId: string,
	languageIds: string[]
): Promise<EditNumber> {
	return patchWorker(
		workerId,
		{ field: 'languages', value: languageIds },
		(status) => `Could not save languages (HTTP ${status}).`
	);
}

/** One accepted CSV row: the source row number the review showed, and the contact it becomes. */
export type ImportRowContact = WorkerImportContact & {
	row: number;
	/** The answers the review chose, by Attribute id, as the Attribute stores them. */
	attributes?: WorkerAttributeValues;
};

/**
 * Creates the accepted rows in one core transaction. `attributeIds` names the Attribute
 * definitions the review saw; the core refuses (`import_stale_vocabulary`) and creates
 * nothing when they changed since. Answers each created id against its source row.
 */
export function importContacts(
	contacts: ImportRowContact[],
	attributeIds: readonly string[]
): Promise<ImportResult> {
	return requestJson(
		'/api/workers',
		jsonInit('POST', { contacts, attributeIds }),
		(status) => `Could not import contacts (HTTP ${status}).`,
		decodeImportResult
	);
}
