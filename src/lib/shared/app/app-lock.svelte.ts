export const appLockContextKey = Symbol('app-lock');

export type AppLockFailure = 'required' | 'wrong' | 'failed';
export type TouchIdOutcome = 'unlocked' | 'cancelled' | 'failed' | 'lockout' | 'unavailable';
export type TouchIdFailure = Exclude<TouchIdOutcome, 'unlocked'>;
export type QuitBlockedKind = 'quit' | 'close';

export interface AppLockHost {
	canLock: () => boolean;
	lockCore: () => Promise<unknown>;
	unlockCore: (passphrase: string) => Promise<unknown>;
	touchIdEnabled?: () => boolean;
	unlockTouchId?: () => Promise<TouchIdOutcome>;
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
 * Owns the open app's lock state, passphrase verification, Touch ID unlock, and quit-blocked
 * notice. Locking covers the window immediately without waiting for saves or dialogs, and tells
 * the core to refuse data requests until the exact passphrase (or an explicit Touch ID click)
 * unlocks it again.
 */
export function createAppLock(host: AppLockHost) {
	let locked = $state(false);
	let passphrase = $state('');
	let busy = $state(false);
	let failure = $state<AppLockFailure | null>(null);
	let touchIdFailure = $state<TouchIdFailure | null>(null);
	let quitBlocked = $state<QuitBlockedKind | null>(null);

	/* Counts the native shell's locks, so an unlock already on its way can tell that the
	   Mac locked again after it was asked for. */
	let nativeLocks = 0;

	/* The lock on its way to the core. An unlock waits for it, or it could land second. */
	let locking: Promise<unknown> = Promise.resolve();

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
		touchIdFailure = null;
		quitBlocked = null;
		host.clearSelection?.();
		try {
			const sent = host.lockCore();
			locking = sent.catch(() => {});
			await sent;
		} catch (error) {
			if (!isAppLockedError(error)) {
				setLocked(false);
			}
		}
	}

	/**
	 * After a successful unlock: whether a native lock arrived meanwhile. The cover then
	 * stays up, and the core is locked again in case the unlock reached it second.
	 */
	async function relockedSince(before: number): Promise<boolean> {
		if (nativeLocks === before) return false;
		try {
			await host.lockCore();
		} catch {
			/* Already locked. The cover stays either way. */
		}
		return true;
	}

	async function unlock(): Promise<boolean> {
		if (busy || !locked) return false;
		const submitted = passphrase;
		failure = null;
		touchIdFailure = null;
		quitBlocked = null;
		if (!submitted.trim() || submitted.includes('\0')) {
			passphrase = '';
			failure = 'required';
			return false;
		}
		passphrase = '';
		busy = true;
		const before = nativeLocks;
		try {
			await locking;
			await host.unlockCore(submitted);
			if (await relockedSince(before)) return false;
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

	async function unlockWithTouchId(): Promise<boolean> {
		if (busy || !locked || !host.touchIdEnabled?.() || !host.unlockTouchId) return false;
		failure = null;
		touchIdFailure = null;
		quitBlocked = null;
		busy = true;
		const before = nativeLocks;
		try {
			await locking;
			const outcome = await host.unlockTouchId();
			if (outcome === 'unlocked') {
				if (await relockedSince(before)) return false;
				setLocked(false);
				host.onUnlocked?.();
				return true;
			}
			touchIdFailure = outcome;
			return false;
		} catch {
			touchIdFailure = 'unavailable';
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
		get showTouchId() {
			return Boolean(host.touchIdEnabled?.() && host.unlockTouchId);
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
		get touchIdFailure() {
			return touchIdFailure;
		},
		get quitBlocked() {
			return quitBlocked;
		},
		lock,
		/** Covers the window immediately when the native shell has already locked the core. */
		lockFromCore() {
			if (!host.canLock()) return;
			nativeLocks += 1;
			if (locked) return;
			setLocked(true);
			passphrase = '';
			failure = null;
			touchIdFailure = null;
			quitBlocked = null;
			host.clearSelection?.();
		},
		unlock,
		unlockWithTouchId,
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
