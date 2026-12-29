import type { AutoLockIdlePreference } from './app-settings.ts';

/** How early before an idle lock the warning appears. */
export const IDLE_WARNING_MS = 30_000;

/** Wall-clock idle limit in milliseconds, or null when idle locking is off. */
export function idleLimitMs(preference: AutoLockIdlePreference): number | null {
	if (preference === 'off') return null;
	const minutes = Number(preference);
	return Number.isFinite(minutes) && minutes > 0 ? minutes * 60_000 : null;
}

export interface IdleLockHost {
	enabled: () => boolean;
	isLocked: () => boolean;
	limit: () => AutoLockIdlePreference;
	lock: () => void;
	now?: () => number;
}

/**
 * Tracks wall-clock idle time for automatic locking, showing a 30-second countdown
 * warning before locking. Only deliberate activity resets the timer — plain pointer
 * movement, focus changes, timers, and Sync do not count.
 */
export function createIdleLock(host: IdleLockHost) {
	const now = host.now ?? (() => Date.now());
	let lastActivityAt = now();
	let warningSeconds = $state<number | null>(null);
	let lastLimit = host.limit();

	function currentLimitMs(): number | null {
		const next = host.limit();
		if (next !== lastLimit) {
			lastLimit = next;
			lastActivityAt = now();
			warningSeconds = null;
		}
		return idleLimitMs(next);
	}

	/** Checks wall-clock remaining time; locks immediately if past the limit. Returns true if locked. */
	function check(): boolean {
		if (!host.enabled() || host.isLocked()) {
			warningSeconds = null;
			return false;
		}
		const limitMs = currentLimitMs();
		if (limitMs === null) {
			warningSeconds = null;
			return false;
		}
		const remaining = lastActivityAt + limitMs - now();
		if (remaining <= 0) {
			warningSeconds = null;
			host.lock();
			return true;
		}
		if (remaining <= IDLE_WARNING_MS) {
			warningSeconds = Math.max(1, Math.ceil(remaining / 1000));
		} else {
			warningSeconds = null;
		}
		return false;
	}

	/**
	 * Records deliberate user activity. Checks expiry FIRST so the first input after a
	 * long pause or wake locks immediately instead of acting on the page.
	 * Returns true if the session had already expired and was locked.
	 */
	function recordActivity(): boolean {
		if (!host.enabled() || host.isLocked()) return false;
		if (check()) return true;
		lastActivityAt = now();
		warningSeconds = null;
		return false;
	}

	function stayUnlocked(): void {
		lastActivityAt = now();
		warningSeconds = null;
	}

	function onUnlocked(): void {
		lastActivityAt = now();
		warningSeconds = null;
	}

	function onWindowReturn(): boolean {
		return check();
	}

	function start(): () => void {
		lastActivityAt = now();
		lastLimit = host.limit();

		const timer = setInterval(() => {
			check();
		}, 500);

		const onDeliberateEvent = (event: Event) => {
			if (event.type === 'pointermove' && (event as PointerEvent).buttons === 0) {
				return;
			}
			if (recordActivity()) {
				event.preventDefault();
				event.stopImmediatePropagation();
			}
		};

		const onVisibilityChange = () => {
			if (document.visibilityState === 'visible') {
				onWindowReturn();
			}
		};

		const onFocusOrShow = () => {
			onWindowReturn();
		};

		const deliberateEvents = [
			'keydown',
			'input',
			'pointerdown',
			'pointermove',
			'click',
			'dragstart',
			'dragover',
			'drop',
			'wheel',
			'scroll',
			'touchstart',
			'touchmove'
		] as const;

		for (const type of deliberateEvents) {
			window.addEventListener(type, onDeliberateEvent, true);
		}
		document.addEventListener('visibilitychange', onVisibilityChange);
		window.addEventListener('focus', onFocusOrShow);
		window.addEventListener('pageshow', onFocusOrShow);

		return () => {
			clearInterval(timer);
			for (const type of deliberateEvents) {
				window.removeEventListener(type, onDeliberateEvent, true);
			}
			document.removeEventListener('visibilitychange', onVisibilityChange);
			window.removeEventListener('focus', onFocusOrShow);
			window.removeEventListener('pageshow', onFocusOrShow);
		};
	}

	return {
		get warningSeconds() {
			return warningSeconds;
		},
		check,
		recordActivity,
		stayUnlocked,
		onUnlocked,
		onWindowReturn,
		start
	};
}
