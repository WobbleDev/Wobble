import { afterEach, expect, it, vi } from 'vitest';
import { createWorksiteSync } from './worksite-sync.svelte.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';

function setup(lifecycleState: SyncStatus['lifecycleState']) {
	let active = 'one';
	let emit: (id: string) => void = () => {};
	const release = vi.fn();
	const refresh = vi.fn<(current: () => boolean) => Promise<void>>().mockResolvedValue(undefined);
	const status = vi.fn(async (): Promise<SyncStatus> => ({
		worksiteId: 'one',
		mode: 'direct_arti',
		lifecycleState,
		epoch: 1,
		lastSyncedAt: null,
		deviceId: null,
		deviceName: null,
		peers: [],
		revokedPeers: [],
		invites: [],
		confirmed: [],
		queued: 0,
		confirmedAt: null,
		uploadedAt: null,
		review: null,
		needsSetup: false,
		needsUpdate: false,
		missingHistory: false,
		conflictBranches: [],
		pending: false,
		retrying: false
	}));
	const account = vi.fn(async (): Promise<SyncAccount> => ({
		configured: true,
		accountId: null,
		email: null,
		deviceName: null,
		worksites: []
	}));
	const sync = createWorksiteSync({
		active: () => active,
		status,
		account,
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
		account,
		send: (id: string) => emit(id),
		change: () => (active = 'two')
	};
}
afterEach(() => vi.useRealTimers());
it.each([
	['disconnected_after_restore', 'restore or sync upgrade', 'Needs attention'],
	['peer_conflict_halted', 'paused', 'Sync paused — conflict'],
	['revoked', 'removed', 'Device removed'],
	['needs_relink', 'paused', 'Needs attention']
] as const)('shows the %s recovery notice', async (state, copy, label) => {
	const { sync } = setup(state);
	await sync.load();
	expect(sync.notice).toContain(copy);
	expect(sync.label).toBe(label);
});
it('says to update only while a newer Wobble’s changes are held', async () => {
	const { sync, status } = setup('active');
	await sync.load();
	expect(sync.notice).toBe('');
	status.mockResolvedValueOnce({ ...sync.status!, needsUpdate: true });
	await sync.load();
	expect(sync.notice).toBe('Update Wobble on this device to get new changes.');
});
it('loads the Active Worksite status and installation-wide account together', async () => {
	const { sync, status, account } = setup('active');
	await sync.load();
	expect(status).toHaveBeenCalledTimes(1);
	expect(account).toHaveBeenCalledTimes(1);
	expect(sync.account?.configured).toBe(true);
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
	const base = {
		...(await status()),
		deviceId: 'a',
		peers: ['a', 'b', 'c'].map((deviceId) => ({
			deviceId,
			deviceName: deviceId,
			thisComputer: deviceId === 'a',
			reachable: false,
			lastSeenAt: null
		})),
		confirmed: ['b']
	};
	status.mockResolvedValue(base);
	await sync.load();
	expect(sync.label).toBe('Delivered to 1 of 2 devices');
	status.mockResolvedValue({ ...base, confirmed: ['b', 'c'] });
	await sync.load();
	expect(sync.label).toBe('Synced');
	status.mockResolvedValue({ ...base, pending: true, queued: 1, confirmed: [] });
	await sync.load();
	expect(sync.label).toBe('Saved locally');
	status.mockResolvedValue({ ...base, peers: [], confirmed: [] });
	await sync.load();
	expect(sync.label).toBe('Waiting for teammates');
});

it('only reports Local only after a successful status read for this Worksite', async () => {
	const { sync, status, change } = setup('active');
	const local = { ...(await status()), mode: 'off' as const };
	expect(sync.label).toBe('Loading…');
	status.mockRejectedValueOnce(new Error('unavailable'));
	await sync.load();
	expect(sync.label).toBe('Unconfirmed');
	expect(sync.failed).toBe(true);
	status.mockResolvedValue(local);
	await sync.load();
	expect(sync.label).toBe('Local only');
	expect(sync.failed).toBe(false);
	status.mockRejectedValueOnce(new Error('unavailable'));
	await sync.load();
	expect(sync.label).toBe('Unconfirmed');
	change();
	const loading = sync.load();
	expect(sync.label).toBe('Loading…');
	await loading;
	expect(sync.status).toBeUndefined();
	expect(sync.failed).toBe(true);
	expect(sync.label).toBe('Unconfirmed');
});
