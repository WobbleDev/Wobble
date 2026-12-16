import { afterEach, it, expect, vi } from 'vitest';
import { createWorksiteSync } from './worksite-sync.svelte.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';

function setup(lifecycleState: SyncStatus['lifecycleState']) {
	let active = 'one';
	let emit: (id: string) => void = () => {};
	const release = vi.fn();
	const refresh = vi.fn<(current: () => boolean) => Promise<void>>().mockResolvedValue(undefined);
	const status = vi.fn(async (): Promise<SyncStatus> => ({
		worksiteId: 'one',
		mode: 'direct_arti',
		active: [],
		revoked: [],
		deviceId: null,
		invites: [],
		branches: [],
		confirmed: [],
		queued: 0,
		confirmedAt: null,
		uploadedAt: null,
		review: null,
		needsSetup: false,
		missingHistory: false,
		pending: false,
		retrying: false,
		lifecycleState
	}));
	const sync = createWorksiteSync({
		active: () => active,
		status,
		refresh,
		listen: async (f) => {
			emit = f;
			return release;
		}
	});
	return {
		sync,
		refresh,
		release,
		status,
		send: (id: string) => emit(id),
		change: () => (active = 'two')
	};
}
afterEach(() => vi.useRealTimers());
it.each([
	['disconnected_after_restore', 'restore or sync upgrade'],
	['peer_conflict_halted', 'Sharing paused'],
	['revoked', 'removed'],
	['needs_relink', 'paused']
] as const)('shows the %s recovery notice', async (state, copy) => {
	const { sync } = setup(state);
	await sync.load();
	expect(sync.notice).toContain(copy);
	expect(sync.label).toBe('Action needed');
});
it('coalesces updates and prevents a late read from replacing another Worksite’s drafts', async () => {
	vi.useFakeTimers();
	const { sync, refresh, release, status, send, change } = setup('active');
	const stop = sync.start();
	send('two');
	await vi.advanceTimersByTimeAsync(110);
	expect(refresh).not.toHaveBeenCalled();
	send('one');
	send('one');
	await vi.advanceTimersByTimeAsync(110);
	expect(refresh).toHaveBeenCalledTimes(1);
	expect(status).toHaveBeenCalledTimes(1);
	const current = refresh.mock.calls[0][0];
	expect(current()).toBe(true);
	change();
	expect(current()).toBe(false);
	stop();
	expect(release).toHaveBeenCalledOnce();
});

it('requires all current peers to confirm and invalidates success on a new save', async () => {
	const { sync, status } = setup('active');
	const base = { ...(await status()), deviceId: 'a', active: ['a', 'b', 'c'], confirmed: ['b'] };
	status.mockResolvedValue(base);
	await sync.load();
	expect(sync.label).toBe('Delivered to 1 of 2 devices');
	status.mockResolvedValue({ ...base, confirmed: ['b', 'c'] });
	await sync.load();
	expect(sync.label).toBe('Synced');
	status.mockResolvedValue({ ...base, pending: true, queued: 1, confirmed: [] });
	await sync.load();
	expect(sync.label).toBe('Saved locally');
	status.mockResolvedValue({ ...base, active: ['a'], confirmed: [] });
	await sync.load();
	expect(sync.label).toBe('Waiting for teammates');
});
