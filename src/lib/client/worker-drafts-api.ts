import type { DraftReply } from '#lib/client/generated/DraftReply.ts';
import type { PendingNoteDraft } from '#lib/client/generated/PendingNoteDraft.ts';
import type { WorkerDraft } from '#lib/client/generated/WorkerDraft.ts';
import type { WorkerDraftInput } from '#lib/client/generated/WorkerDraftInput.ts';
import { isRecord } from './api-decode.ts';
import { jsonInit, requestJson, requestVoid } from './request-json.ts';

export type { PendingNoteDraft, WorkerDraft, WorkerDraftInput };

export function decodeDraft(value: unknown): WorkerDraft | null {
	const draft = value as DraftReply['draft'] | undefined;
	if (draft === null || draft === undefined) return null;
	return {
		update: draft.update,
		pendingNote: { text: draft.pendingNote.text },
		base: draft.base === null ? null : draft.base,
		updatedAt: draft.updatedAt
	};
}

/** The stored draft for one Worker (or the sentinel "new"), or null. */
export function getWorkerDraft(workerId: string): Promise<WorkerDraft | null> {
	return requestJson(
		`/api/worker-drafts/${encodeURIComponent(workerId)}`,
		{ method: 'GET' },
		(status) => `Could not load the draft (HTTP ${status}).`,
		(value) => decodeDraft(isRecord(value) ? value.draft : undefined)
	);
}

/** Writes (or replaces) one Worker's draft. */
export function saveWorkerDraft(workerId: string, draft: WorkerDraftInput): Promise<void> {
	return requestVoid(
		`/api/worker-drafts/${encodeURIComponent(workerId)}`,
		jsonInit('PUT', draft),
		(status) => `Could not save the draft (HTTP ${status}).`
	);
}

/** Forgets one Worker's draft. */
export function deleteWorkerDraft(workerId: string): Promise<void> {
	return requestVoid(
		`/api/worker-drafts/${encodeURIComponent(workerId)}`,
		{ method: 'DELETE' },
		(status) => `Could not discard the draft (HTTP ${status}).`
	);
}
