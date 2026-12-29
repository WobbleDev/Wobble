import { describe, expect, it, vi } from 'vitest';
import type { AutoLockIdlePreference } from './app-settings.ts';
import { createIdleLock } from './idle-lock.svelte.ts';

describe('createIdleLock', () => {
	it('warns 30s before locking, cancels on activity, and locks on expiry or wall-clock jump', () => {
		let clock = 1_000_000;
		let locked = false;
		let limit: AutoLockIdlePreference = '1';
		const lock = vi.fn(() => {
			locked = true;
		});

		const idle = createIdleLock({
			enabled: () => true,
			isLocked: () => locked,
			limit: () => limit,
			lock,
			now: () => clock
		});

		// 29s elapsed (31s remaining): no warning yet.
		clock += 29_000;
		expect(idle.check()).toBe(false);
		expect(idle.warningSeconds).toBeNull();

		// 30s elapsed (30s remaining): warning appears.
		clock += 1_000;
		expect(idle.check()).toBe(false);
		expect(idle.warningSeconds).toBe(30);

		// Deliberate activity cancels the warning and resets the clock.
		expect(idle.recordActivity()).toBe(false);
		expect(idle.warningSeconds).toBeNull();

		// Advance past the 60s limit (e.g. while asleep) without intermediate ticks.
		clock += 65_000;
		// Window returning checks wall clock and locks immediately.
		expect(idle.onWindowReturn()).toBe(true);
		expect(lock).toHaveBeenCalledTimes(1);
		expect(locked).toBe(true);

		// Unlocking resets the idle timer.
		locked = false;
		idle.onUnlocked();
		clock += 10_000;
		expect(idle.check()).toBe(false);
		expect(lock).toHaveBeenCalledTimes(1);

		// First input after a wall-clock jump past the limit locks instead of acting.
		clock += 60_000;
		expect(idle.recordActivity()).toBe(true);
		expect(lock).toHaveBeenCalledTimes(2);

		// Turning idle lock off never locks.
		locked = false;
		limit = 'off';
		idle.onUnlocked();
		clock += 600_000;
		expect(idle.check()).toBe(false);
		expect(idle.warningSeconds).toBeNull();
		expect(lock).toHaveBeenCalledTimes(2);
	});
});
