export const appLockContextKey = Symbol('app-lock');

export type AppLockFailure = 'required' | 'wrong' | 'failed';
export type QuitBlockedKind = 'quit' | 'close';

export interface AppLockHost {
	canLock: () => boolean;
	lockCore: () => Promise<unknown>;
	unlockCore: (passphrase: string) => Promise<unknown>;
	onUnlocked?: () => void;
	clearSelection?: () => void;
}

function errorCode(error: unknown): string | undefined {
	return typeof error === 'object' &&
		error !== null &&
		'code' in error &&
		typeof error.code === 'string'
		? error.code
		: undefined;
}

/** Whether a failed core call was refused because Wobble is currently locked. */
export function isAppLockedError(error: unknown): boolean {
	return errorCode(error) === 'app_locked';
}

let activeLockReaders = 0;
let currentLockedState = false;

/** Whether the open app is currently covered by the app lock. */
export function isAppLocked(): boolean {
	return activeLockReaders > 0 && currentLockedState;
}

/**
 * Owns the open app's lock state, passphrase verification, and quit-blocked notice.
 * Locking covers the window immediately without waiting for saves or dialogs, and tells
 * the core to refuse data requests until the exact passphrase unlocks it again.
 */
export function createAppLock(host: AppLockHost) {
	let locked = $state(false);
	let passphrase = $state('');
	let busy = $state(false);
	let failure = $state<AppLockFailure | null>(null);
	let quitBlocked = $state<QuitBlockedKind | null>(null);

	activeLockReaders += 1;

	function setLocked(next: boolean) {
		locked = next;
		currentLockedState = next;
	}

	async function lock(): Promise<void> {
		if (locked || !host.canLock()) return;
		setLocked(true);
		passphrase = '';
		failure = null;
		quitBlocked = null;
		host.clearSelection?.();
		try {
			await host.lockCore();
		} catch (error) {
			if (!isAppLockedError(error)) {
				setLocked(false);
			}
		}
	}

	async function unlock(): Promise<boolean> {
		if (busy || !locked) return false;
		const submitted = passphrase;
		failure = null;
		quitBlocked = null;
		if (!submitted.trim() || submitted.includes('\0')) {
			passphrase = '';
			failure = 'required';
			return false;
		}
		passphrase = '';
		busy = true;
		try {
			await host.unlockCore(submitted);
			setLocked(false);
			host.onUnlocked?.();
			return true;
		} catch (error) {
			failure = errorCode(error) === 'boot_wrong_key' ? 'wrong' : 'failed';
			return false;
		} finally {
			busy = false;
		}
	}

	return {
		get locked() {
			return locked;
		},
		get canLock() {
			return host.canLock();
		},
		get passphrase() {
			return passphrase;
		},
		set passphrase(value: string) {
			passphrase = value;
		},
		get busy() {
			return busy;
		},
		get failure() {
			return failure;
		},
		get quitBlocked() {
			return quitBlocked;
		},
		lock,
		/** Covers the window immediately when the native shell has already locked the core. */
		lockFromCore() {
			if (locked || !host.canLock()) return;
			setLocked(true);
			passphrase = '';
			failure = null;
			quitBlocked = null;
			host.clearSelection?.();
		},
		unlock,
		showQuitBlocked(kind: QuitBlockedKind) {
			if (!locked) return;
			quitBlocked = kind;
		},
		dispose() {
			activeLockReaders = Math.max(0, activeLockReaders - 1);
			if (activeLockReaders === 0) currentLockedState = false;
		}
	};
}

export type AppLock = ReturnType<typeof createAppLock>;
