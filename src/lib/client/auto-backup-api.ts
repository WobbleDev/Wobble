import type { AutoBackupFailure } from '#lib/client/generated/AutoBackupFailure.ts';
import type { AutoBackupFrequency } from '#lib/client/generated/AutoBackupFrequency.ts';
import type { AutoBackupStatus } from '#lib/client/generated/AutoBackupStatus.ts';
import { isRecord } from './api-decode.ts';
import { jsonInit, requestJson } from './request-json.ts';

export type { AutoBackupFrequency, AutoBackupStatus };

export const autoBackupFrequencies = [
	'daily',
	'weekly'
] as const satisfies readonly AutoBackupFrequency[];

export type AutoBackupChange = { enabled: boolean } | { frequency: AutoBackupFrequency };

function isFailure(value: unknown): value is AutoBackupFailure {
	return (
		isRecord(value) &&
		typeof value.at === 'string' &&
		typeof value.code === 'string' &&
		typeof value.message === 'string'
	);
}

export function decodeAutoBackupStatus(value: unknown): AutoBackupStatus {
	const status = isRecord(value) ? value.autoBackup : undefined;
	if (
		!isRecord(status) ||
		typeof status.available !== 'boolean' ||
		typeof status.enabled !== 'boolean' ||
		!autoBackupFrequencies.includes(status.frequency as AutoBackupFrequency) ||
		!(status.lastBackupAt === null || typeof status.lastBackupAt === 'string') ||
		!(status.failure === null || isFailure(status.failure))
	) {
		throw new Error('Automatic backup response was invalid.');
	}

	return {
		available: status.available,
		enabled: status.enabled,
		frequency: status.frequency as AutoBackupFrequency,
		lastBackupAt: status.lastBackupAt,
		failure: status.failure
	};
}

export function getAutoBackup(): Promise<AutoBackupStatus> {
	return requestJson(
		'/api/auto-backup',
		{ cache: 'no-store' },
		(status) => `Automatic backup poll failed with status ${status}.`,
		decodeAutoBackupStatus
	);
}

/** Turns it on or off, or changes how often; the reply is the fresh status. */
export function saveAutoBackup(change: AutoBackupChange): Promise<AutoBackupStatus> {
	return requestJson(
		'/api/auto-backup',
		{ ...jsonInit('PUT', change), cache: 'no-store' },
		(status) => `Automatic backup save failed with status ${status}.`,
		decodeAutoBackupStatus
	);
}

/**
 * Asks the core to write a copy if one is due, or now with `force` ("Back up now"). The core
 * decides, so a repeat call, a second window or a restart never doubles up. A copy that
 * fails is not a thrown error: it comes back as `status.failure`.
 */
export function runAutoBackup(force = false): Promise<AutoBackupStatus> {
	return requestJson(
		'/api/auto-backup/run',
		{ ...jsonInit('POST', { force }), cache: 'no-store' },
		(status) => `Automatic backup failed with status ${status}.`,
		decodeAutoBackupStatus
	);
}
