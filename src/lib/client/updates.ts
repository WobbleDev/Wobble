/**
 * App update IPC bridge. All network, signature verification, safety-copy, and install
 * work happens in Rust (`src-tauri/src/updater.rs`). Never checks in dev builds or the browser.
 */
import { isDesktopApp } from './call.ts';

export interface AvailableUpdate {
	version: string;
	notes: string;
	pubDate: string | null;
}

export interface UpdateProgress {
	downloaded: number;
	total: number | null;
}

export type UpdateCheckReply =
	| { status: 'disabled' }
	| { status: 'ignored' }
	| { status: 'upToDate'; currentVersion: string }
	| { status: 'available'; currentVersion: string; update: AvailableUpdate }
	| { status: 'failed'; code: string };

export type UpdateInstallReply =
	| { status: 'ignored' }
	| { status: 'noUpdate' }
	| { status: 'downloadFailed'; code: string }
	| { status: 'safetyCopyFailed'; code: string }
	| { status: 'installed' }
	| { status: 'installFailedRestarted'; code: string };

/** Whether this build can check for and install updates (built desktop app only). */
export function updatesSupported(): boolean {
	return isDesktopApp() && !import.meta.env.DEV;
}

export async function checkForUpdate(): Promise<UpdateCheckReply> {
	if (!updatesSupported()) return { status: 'disabled' };
	const { invoke } = await import('@tauri-apps/api/core');
	return await invoke<UpdateCheckReply>('check_for_update');
}

export async function installUpdate(expectedVersion: string): Promise<UpdateInstallReply> {
	if (!updatesSupported()) return { status: 'ignored' };
	const { invoke } = await import('@tauri-apps/api/core');
	return await invoke<UpdateInstallReply>('install_update', { expectedVersion });
}

export function onUpdateProgress(onProgress: (progress: UpdateProgress) => void): () => void {
	if (!updatesSupported()) return () => {};
	let unlisten: (() => void) | undefined;
	let removed = false;
	void import('@tauri-apps/api/event').then(async ({ listen }) => {
		const off = await listen<UpdateProgress>('wobble://update-progress', (event) => {
			onProgress(event.payload);
		});
		if (removed) off();
		else unlisten = off;
	});
	return () => {
		removed = true;
		unlisten?.();
	};
}
