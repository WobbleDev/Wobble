import type { ImportReply } from '#lib/client/generated/ImportReply.ts';
import type { WorksiteReply } from '#lib/client/generated/WorksiteReply.ts';

export type { ImportReply as ImportResult };

export function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Narrows a successful import body to its ordered row-to-id pairs. */
export function decodeImportResult(value: unknown): ImportReply {
	const reply = value as ImportReply;
	if (!Array.isArray(reply.created) || reply.created.length !== reply.imported) {
		throw new Error('Server returned an invalid import result.');
	}

	return { imported: reply.imported, created: reply.created.map(({ row, id }) => ({ row, id })) };
}

/** Narrows a successful worksite body to the id the client should remember. */
export function decodeWorksiteId(value: unknown): string {
	const reply = value as WorksiteReply;
	if (reply.worksite === null) {
		throw new Error('Server returned an invalid worksite.');
	}

	return reply.worksite.id;
}

/** Worker counts by Worksite id, from `GET /api/worksite/counts`. */
export function decodeWorksiteCounts(value: unknown): Record<string, number> {
	const counts = isRecord(value) ? value.counts : undefined;
	if (!Array.isArray(counts)) throw new Error('Server returned invalid worksite counts.');
	const byId: Record<string, number> = {};
	for (const entry of counts) {
		if (
			!isRecord(entry) ||
			typeof entry.worksiteId !== 'string' ||
			typeof entry.workers !== 'number' ||
			!Number.isInteger(entry.workers) ||
			entry.workers < 0
		) {
			throw new Error('Server returned invalid worksite counts.');
		}
		byId[entry.worksiteId] = entry.workers;
	}
	return byId;
}

/** Narrows a successful restore or erase body to the safety copy it wrote. */
export function decodeSafetyCopyPath(value: unknown): string {
	const path = isRecord(value) ? value.safetyCopyPath : undefined;
	if (typeof path !== 'string' || path.length === 0) {
		throw new Error('Server returned an invalid safety copy path.');
	}

	return path;
}
