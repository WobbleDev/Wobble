import { isAppSettings, type AppSettings } from '#lib/shared/app/app-settings.ts';
import type { DataFileInfo } from '#lib/client/generated/DataFileInfo.ts';
import type { ImportReply } from '#lib/client/generated/ImportReply.ts';
import type { WorksiteReply } from '#lib/client/generated/WorksiteReply.ts';

export type { DataFileInfo };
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

/** Narrows a successful data-file body; an unreadable field stays null rather than invented. */
export function decodeDataFile(value: unknown): DataFileInfo {
	const path = isRecord(value) ? value.path : undefined;
	if (typeof path !== 'string' || path.length === 0) {
		throw new Error('Server returned an invalid data file path.');
	}

	const size = isRecord(value) ? value.sizeBytes : undefined;
	const sizeBytes = typeof size === 'number' && Number.isInteger(size) && size >= 0 ? size : null;
	const modified = isRecord(value) ? value.modifiedAt : undefined;
	const modifiedAt =
		typeof modified === 'string' && !Number.isNaN(Date.parse(modified)) ? modified : null;

	return { path, sizeBytes, modifiedAt };
}

/** Narrows a successful restore or erase body to the safety copy it wrote. */
export function decodeSafetyCopyPath(value: unknown): string {
	const path = isRecord(value) ? value.safetyCopyPath : undefined;
	if (typeof path !== 'string' || path.length === 0) {
		throw new Error('Server returned an invalid safety copy path.');
	}

	return path;
}

/** Narrows a successful settings body to the AppSettings it carries. */
export function decodeSettings(value: unknown): AppSettings {
	const settings = isRecord(value) ? value.settings : undefined;
	if (!isAppSettings(settings)) {
		throw new Error('Settings response was invalid.');
	}

	return settings;
}
