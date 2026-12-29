/**
 * The desktop window, as the frontend sees it. Every call is a no-op outside the Tauri
 * shell (the dev server, the shim, the Playwright runs), and the Tauri modules are
 * imported lazily so those paths never load them.
 */
import { isDesktopApp } from './call.ts';

/**
 * Shows the window, which tauri.conf.json starts hidden so the user never sees it blank.
 * Waits two frames, so the themed first paint has landed. The shell shows it anyway after
 * a few seconds if this never runs.
 */
export async function showWindowAfterFirstPaint(): Promise<void> {
	if (!isDesktopApp()) return;
	await new Promise<void>((done) =>
		requestAnimationFrame(() => requestAnimationFrame(() => done()))
	);
	const { getCurrentWindow } = await import('@tauri-apps/api/window');
	await getCurrentWindow().show();
}

/** Browser stand-ins for the shell's close, quit and lock requests, so e2e can drive them. */
const CLOSE_REQUESTED_BROWSER_EVENT = 'wobble:close-requested';
const QUIT_REQUESTED_BROWSER_EVENT = 'wobble:quit-requested';
const LOCK_REQUESTED_BROWSER_EVENT = 'wobble:lock-requested';
const SYSTEM_LOCKED_BROWSER_EVENT = 'wobble:system-locked';

function onBrowserEvent(name: string, onRequest: () => void): () => void {
	const listener = () => onRequest();
	window.addEventListener(name, listener);
	return () => window.removeEventListener(name, listener);
}

/**
 * Calls `onRequest` when the user asks to close the window (its red button). The window stays
 * open: closing it ends the app, so the handler calls `exitApp`, or does nothing to stay.
 * Returns a function that removes the listener.
 */
export function onWindowCloseRequested(onRequest: () => void): () => void {
	if (!isDesktopApp()) return onBrowserEvent(CLOSE_REQUESTED_BROWSER_EVENT, onRequest);
	let unlisten: (() => void) | undefined;
	let removed = false;
	void import('@tauri-apps/api/window').then(async ({ getCurrentWindow }) => {
		const off = await getCurrentWindow().onCloseRequested((event) => {
			event.preventDefault();
			onRequest();
		});
		if (removed) off();
		else unlisten = off;
	});
	return () => {
		removed = true;
		unlisten?.();
	};
}

/** Fired in the browser where the desktop shell would exit; e2e listens for it. */
const EXIT_REQUESTED_BROWSER_EVENT = 'wobble:exit-requested';

/**
 * Calls `onRequest` when the user asks to quit the app (Cmd+Q, the app menu, the Dock).
 * The core waits for the page: this acknowledges at once so its fallback timer stands
 * down, and the handler decides, calling `exitApp` to quit and doing nothing to stay.
 * Outside the shell the same handler runs on a window event, which the e2e suite fires.
 * Returns a function that removes the listener.
 */
export function onQuitRequested(onRequest: () => void): () => void {
	if (!isDesktopApp()) return onBrowserEvent(QUIT_REQUESTED_BROWSER_EVENT, onRequest);
	let unlisten: (() => void) | undefined;
	let removed = false;
	void Promise.all([import('@tauri-apps/api/event'), import('@tauri-apps/api/core')]).then(
		async ([{ listen }, { invoke }]) => {
			const off = await listen('quit-requested', () => {
				void invoke('quit_ack');
				onRequest();
			});
			if (removed) off();
			else unlisten = off;
		}
	);
	return () => {
		removed = true;
		unlisten?.();
	};
}

/**
 * Calls `onRequest` when the native menu asks to lock Wobble (Cmd+L / Lock Wobble).
 * Outside the shell the same handler runs on a window event, which tests can fire.
 * Returns a function that removes the listener.
 */
export function onLockRequested(onRequest: () => void): () => void {
	if (!isDesktopApp()) return onBrowserEvent(LOCK_REQUESTED_BROWSER_EVENT, onRequest);
	let unlisten: (() => void) | undefined;
	let removed = false;
	void import('@tauri-apps/api/event').then(async ({ listen }) => {
		const off = await listen('lock-requested', () => onRequest());
		if (removed) off();
		else unlisten = off;
	});
	return () => {
		removed = true;
		unlisten?.();
	};
}

/**
 * Calls `onLocked` when the native shell already locked the core (e.g. Mac sleep,
 * fast user switching, or screen lock), so the page puts up the cover immediately.
 */
export function onSystemLocked(onLocked: () => void): () => void {
	if (!isDesktopApp()) return onBrowserEvent(SYSTEM_LOCKED_BROWSER_EVENT, onLocked);
	let unlisten: (() => void) | undefined;
	let removed = false;
	void import('@tauri-apps/api/event').then(async ({ listen }) => {
		const off = await listen('system-locked', () => onLocked());
		if (removed) off();
		else unlisten = off;
	});
	return () => {
		removed = true;
		unlisten?.();
	};
}

/**
 * Clears the saved window state and returns the window to tauri.conf.json's default size
 * and place. No-op outside the desktop shell.
 */
export async function resetWindow(): Promise<void> {
	if (!isDesktopApp()) return;
	const { invoke } = await import('@tauri-apps/api/core');
	await invoke('reset_window');
}

/** Quits the app (the core exits). In the browser it fires a window event instead. */
export async function exitApp(): Promise<void> {
	if (!isDesktopApp()) {
		window.dispatchEvent(new Event(EXIT_REQUESTED_BROWSER_EVENT));
		return;
	}
	const { invoke } = await import('@tauri-apps/api/core');
	await invoke('exit_app');
}

export type TouchIdOutcome = 'unlocked' | 'cancelled' | 'failed' | 'lockout' | 'unavailable';

/** Whether Touch ID is available and enrolled on this Mac. Always false outside the desktop shell. */
export async function isTouchIdAvailable(): Promise<boolean> {
	if (!isDesktopApp()) return false;
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<boolean>('touch_id_available');
	} catch {
		return false;
	}
}

/** Prompts for Touch ID once without unlocking the core (used when turning the setting on). */
export async function verifyTouchId(reason: string): Promise<TouchIdOutcome> {
	if (!isDesktopApp()) return 'unavailable';
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<TouchIdOutcome>('touch_id_verify', { reason });
	} catch {
		return 'unavailable';
	}
}

/** Prompts for Touch ID and unlocks the running, locked core on success. */
export async function unlockWithTouchId(reason: string): Promise<TouchIdOutcome> {
	if (!isDesktopApp()) return 'unavailable';
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<TouchIdOutcome>('touch_id_unlock', { reason });
	} catch {
		return 'unavailable';
	}
}

export type TouchIdLaunchEnableOutcome = 'enabled' | 'wrongPassphrase' | 'unavailable';

export interface TouchIdLaunchUnlockResult<TStatus = unknown> {
	outcome: TouchIdOutcome;
	status: TStatus | null;
}

/** Whether this Mac has a security chip and Touch ID available for launch unlock. */
export async function isTouchIdLaunchAvailable(): Promise<boolean> {
	if (!isDesktopApp()) return false;
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<boolean>('touch_id_launch_available');
	} catch {
		return false;
	}
}

/** Whether a sealed launch-unlock file exists beside the database and Touch ID is available. */
export async function isTouchIdLaunchReady(): Promise<boolean> {
	if (!isDesktopApp()) return false;
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<boolean>('touch_id_launch_ready');
	} catch {
		return false;
	}
}

/** Verifies the passphrase in the host and seals it with a Secure Enclave key beside the DB. */
export async function enableTouchIdLaunch(passphrase: string): Promise<TouchIdLaunchEnableOutcome> {
	if (!isDesktopApp()) return 'unavailable';
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<TouchIdLaunchEnableOutcome>('touch_id_launch_enable', { passphrase });
	} catch {
		return 'unavailable';
	}
}

/** Deletes the sealed launch-unlock file beside the database. */
export async function disableTouchIdLaunch(): Promise<void> {
	if (!isDesktopApp()) return;
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		await invoke('touch_id_launch_disable');
	} catch {
		/* Ignore when outside the desktop shell. */
	}
}

/** Prompts for Touch ID on the start screen and unlocks the database in the host. */
export async function unlockAtLaunchWithTouchId<TStatus = unknown>(
	reason: string
): Promise<TouchIdLaunchUnlockResult<TStatus>> {
	if (!isDesktopApp()) return { outcome: 'unavailable', status: null };
	try {
		const { invoke } = await import('@tauri-apps/api/core');
		return await invoke<TouchIdLaunchUnlockResult<TStatus>>('touch_id_launch_unlock', { reason });
	} catch {
		return { outcome: 'unavailable', status: null };
	}
}
