import type { MergeChoice } from '#lib/client/generated/MergeChoice.ts';
import type { MergeCommitted } from '#lib/client/generated/MergeCommitted.ts';
import type { MergeDecisions } from '#lib/client/generated/MergeDecisions.ts';
import type { MergePreview } from '#lib/client/generated/MergePreview.ts';
import { jsonInit, requestEdit, requestJson, type EditNumber } from './request-json.ts';

export type { MergeChoice, MergeCommitted, MergeDecisions, MergePreview };

const mergeRoute = '/api/worker-merge';

/** What merging two Workers would decide and union. The core writes nothing. */
export function previewWorkerMerge(survivorId: string, absorbedId: string): Promise<MergePreview> {
	return requestJson(
		`${mergeRoute}/preview`,
		jsonInit('POST', { survivorId, absorbedId }),
		(status) => `Could not preview the merge (HTTP ${status}).`,
		(value) => value as MergePreview
	);
}

/**
 * Merges the second Worker into the first in one core transaction, and answers the reply with
 * the edit's number, which Undo takes. `readSet` is the preview's opaque digest; the core
 * refuses (`merge_stale`) when the Workers changed since.
 */
export async function mergeWorkers(
	survivorId: string,
	absorbedId: string,
	readSet: string,
	decisions: MergeDecisions
): Promise<MergeCommitted & { edit: EditNumber }> {
	const { body, edit } = await requestEdit(
		mergeRoute,
		jsonInit('POST', { survivorId, absorbedId, readSet, decisions }),
		(status) => `Could not merge the workers (HTTP ${status}).`
	);
	return { ...(body as MergeCommitted), edit };
}
