import type { RuntimeReply } from '#lib/client/generated/RuntimeReply.ts';
import { requestJson } from './request-json.ts';

export type { RuntimeReply as RuntimeInfo };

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

/**
 * Shows the log folder in the platform's file manager. The shell knows where it is, so no
 * path crosses from the page.
 */
export async function revealLogFolder(): Promise<void> {
	const { invoke } = await import('@tauri-apps/api/core');
	await invoke('reveal_log_folder');
}
