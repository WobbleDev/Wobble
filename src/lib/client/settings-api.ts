import type { RecentLogs } from '#lib/client/generated/RecentLogs.ts';
import type { RuntimeReply } from '#lib/client/generated/RuntimeReply.ts';
import type { AppSettings, AppSettingsUpdate } from '#lib/shared/app/app-settings.ts';
import { decodeSettings, isRecord } from './api-decode.ts';
import { jsonInit, requestJson } from './request-json.ts';

export type { RecentLogs };
export type { RuntimeReply as RuntimeInfo };

export function getAppSettings(): Promise<AppSettings> {
	return requestJson(
		'/api/settings',
		{ cache: 'no-store' },
		(status) => `Settings poll failed with status ${status}.`,
		decodeSettings
	);
}

export function saveAppSettings(update: AppSettingsUpdate): Promise<AppSettings> {
	return requestJson(
		'/api/settings',
		{ ...jsonInit('PUT', update), cache: 'no-store' },
		(status) => `Settings save failed with status ${status}.`,
		decodeSettings
	);
}

/** Deletes every settings row; the reply carries the fresh defaults. */
export function resetAppSettings(): Promise<AppSettings> {
	return requestJson(
		'/api/settings',
		{ method: 'DELETE', cache: 'no-store' },
		(status) => `Settings reset failed with status ${status}.`,
		decodeSettings
	);
}

/**
 * Reads the running installation's identity: build, platform, application version and
 * the active database schema. The core resolves them from the process itself; the
 * browser shows Unavailable for anything it cannot resolve.
 */
export function getRuntimeInfo(): Promise<RuntimeReply> {
	return requestJson(
		'/api/runtime',
		{},
		(status) => `Could not read the runtime details (HTTP ${status}).`,
		(value) => value as RuntimeReply
	);
}

function decodeLogs(value: unknown): RecentLogs {
	if (
		!isRecord(value) ||
		typeof value.available !== 'boolean' ||
		!Array.isArray(value.lines) ||
		!value.lines.every((line) => typeof line === 'string')
	) {
		throw new Error('Log response was invalid.');
	}

	return { available: value.available, lines: value.lines };
}

/**
 * Reads the newest log lines from the core. The log holds events, routes, statuses, error
 * codes and ids only, so what comes back is safe to paste into a bug report.
 */
export function getRecentLogs(lines = 200): Promise<RecentLogs> {
	return requestJson(
		`/api/logs?lines=${lines}`,
		{ cache: 'no-store' },
		(status) => `Log read failed with status ${status}.`,
		decodeLogs
	);
}

/**
 * Shows the log folder in the platform's file manager. The shell knows where it is, so no
 * path crosses from the page.
 */
export async function revealLogFolder(): Promise<void> {
	const { invoke } = await import('@tauri-apps/api/core');
	await invoke('reveal_log_folder');
}
