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

		const isActive = () => host.enabled() && !host.isLocked() && host.limit() !== 'off';
		let timer: ReturnType<typeof setInterval> | null = null;
		let listenersAttached = false;

		const onDeliberateEvent = (event: Event) => {
			if (event.type === 'pointermove' && (event as PointerEvent).buttons === 0) {
				return;
			}
			if (recordActivity()) {
				event.preventDefault();
				event.stopImmediatePropagation();
			}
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

		const syncTimer = () => {
			const shouldTick = isActive() && document.visibilityState === 'visible';
			if (shouldTick && timer === null) {
				timer = setInterval(() => {
					check();
				}, 500);
			} else if (!shouldTick && timer !== null) {
				clearInterval(timer);
				timer = null;
			}
		};

		const attachListeners = () => {
			if (listenersAttached) return;
			listenersAttached = true;
			for (const type of deliberateEvents) {
				window.addEventListener(
					type,
					onDeliberateEvent,
					type === 'scroll' ? { capture: true, passive: true } : true
				);
			}
		};

		const detachListeners = () => {
			if (!listenersAttached) return;
			listenersAttached = false;
			for (const type of deliberateEvents) {
				window.removeEventListener(type, onDeliberateEvent, true);
			}
		};

		const syncActive = () => {
			if (isActive()) {
				attachListeners();
			} else {
				detachListeners();
			}
			syncTimer();
		};

		const onVisibilityChange = () => {
			if (document.visibilityState === 'visible') {
				onWindowReturn();
			}
			syncTimer();
		};

		const onFocusOrShow = () => {
			onWindowReturn();
			syncActive();
		};

		const stopEffect = $effect.root(() => {
			$effect(() => {
				// Track reactive dependencies so listeners and timers pause when idle lock is off or locked.
				void host.enabled();
				void host.isLocked();
				void host.limit();
				syncActive();
			});
		});

		document.addEventListener('visibilitychange', onVisibilityChange);
		window.addEventListener('focus', onFocusOrShow);
		window.addEventListener('pageshow', onFocusOrShow);

		return () => {
			stopEffect();
			if (timer !== null) clearInterval(timer);
			detachListeners();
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
