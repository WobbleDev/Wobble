import { describe, expect, it, vi } from 'vitest';
import { createAppLock, isAppLocked } from './app-lock.svelte.ts';

describe('createAppLock', () => {
	it('locks immediately, clears selection, and unlocks only with the right passphrase', async () => {
		const clearSelection = vi.fn();
		const onUnlocked = vi.fn();
		const lockCore = vi.fn().mockResolvedValue({ state: 'locked', appLocked: true });
		const unlockCore = vi.fn().mockImplementation(async (passphrase: string) => {
			if (passphrase !== '  exact phrase  ') {
				throw Object.assign(new Error('wrong'), { code: 'boot_wrong_key' });
			}
			return { state: 'open', encrypted: true };
		});

		const appLock = createAppLock({
			canLock: () => true,
			lockCore,
			unlockCore,
			onUnlocked,
			clearSelection
		});

		expect(appLock.locked).toBe(false);
		expect(isAppLocked()).toBe(false);

		await appLock.lock();
		expect(appLock.locked).toBe(true);
		expect(isAppLocked()).toBe(true);
		expect(clearSelection).toHaveBeenCalledTimes(1);
		expect(lockCore).toHaveBeenCalledTimes(1);

		// Empty / whitespace passphrase stays locked with required error.
		appLock.passphrase = '   ';
		expect(await appLock.unlock()).toBe(false);
		expect(appLock.failure).toBe('required');
		expect(appLock.locked).toBe(true);

		// Wrong passphrase (spaces trimmed) stays locked with wrong error.
		appLock.passphrase = 'exact phrase';
		expect(await appLock.unlock()).toBe(false);
		expect(appLock.failure).toBe('wrong');
		expect(appLock.locked).toBe(true);
		expect(appLock.passphrase).toBe('');

		// Quit blocked notice is shown while locked and cleared on unlock.
		appLock.showQuitBlocked('quit');
		expect(appLock.quitBlocked).toBe('quit');

		// Exact passphrase unlocks and notifies onUnlocked.
		appLock.passphrase = '  exact phrase  ';
		expect(await appLock.unlock()).toBe(true);
		expect(appLock.locked).toBe(false);
		expect(isAppLocked()).toBe(false);
		expect(appLock.failure).toBeNull();
		expect(appLock.quitBlocked).toBeNull();
		expect(onUnlocked).toHaveBeenCalledTimes(1);

		appLock.dispose();
	});

	it('does nothing when the database cannot lock', async () => {
		const lockCore = vi.fn();
		const appLock = createAppLock({
			canLock: () => false,
			lockCore,
			unlockCore: vi.fn()
		});

		await appLock.lock();
		expect(appLock.locked).toBe(false);
		expect(lockCore).not.toHaveBeenCalled();

		appLock.dispose();
	});

	it('never prompts Touch ID on lock, reports every failure outcome while staying locked, and unlocks on click', async () => {
		let touchIdReady = true;
		const onUnlocked = vi.fn();
		const unlockTouchId = vi.fn();
		const unlockCore = vi.fn().mockResolvedValue({ state: 'open', encrypted: true });

		const appLock = createAppLock({
			canLock: () => true,
			lockCore: vi.fn().mockResolvedValue({ state: 'locked', appLocked: true }),
			unlockCore,
			touchIdEnabled: () => touchIdReady,
			unlockTouchId,
			onUnlocked
		});

		await appLock.lock();
		expect(appLock.locked).toBe(true);
		expect(appLock.showTouchId).toBe(true);
		expect(unlockTouchId).not.toHaveBeenCalled();

		// Every non-unlocked outcome leaves Wobble locked with its specific failure recorded.
		for (const outcome of ['cancelled', 'failed', 'lockout', 'unavailable'] as const) {
			unlockTouchId.mockResolvedValueOnce(outcome);
			expect(await appLock.unlockWithTouchId()).toBe(false);
			expect(appLock.locked).toBe(true);
			expect(appLock.touchIdFailure).toBe(outcome);
			expect(onUnlocked).not.toHaveBeenCalled();
		}

		// Passphrase still unlocks after Touch ID failures.
		appLock.passphrase = 'synthetic fallback passphrase';
		expect(await appLock.unlock()).toBe(true);
		expect(appLock.locked).toBe(false);
		expect(appLock.touchIdFailure).toBeNull();
		expect(onUnlocked).toHaveBeenCalledTimes(1);

		// Lock again via core notice: still no automatic Touch ID prompt.
		appLock.lockFromCore();
		expect(appLock.locked).toBe(true);
		expect(unlockTouchId).toHaveBeenCalledTimes(4);

		// Explicit Touch ID click unlocks when the host confirms unlocked.
		unlockTouchId.mockResolvedValueOnce('unlocked');
		expect(await appLock.unlockWithTouchId()).toBe(true);
		expect(appLock.locked).toBe(false);
		expect(appLock.touchIdFailure).toBeNull();
		expect(onUnlocked).toHaveBeenCalledTimes(2);

		// When Touch ID is unavailable or turned off, the button is hidden and click is ignored.
		touchIdReady = false;
		await appLock.lock();
		expect(appLock.showTouchId).toBe(false);
		expect(await appLock.unlockWithTouchId()).toBe(false);
		expect(unlockTouchId).toHaveBeenCalledTimes(5);

		appLock.dispose();
	});
});
