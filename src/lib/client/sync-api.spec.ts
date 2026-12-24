import { afterEach, expect, it, vi } from 'vitest';
import { jsonResponse, stubStorage } from '#lib/testing/http.ts';
import { syncStatus, syncAccount, syncAction } from './sync-api.ts';
import { eraseAllData } from './data-api.ts';
import { storeActiveWorksiteId } from './active-worksite-storage.ts';

afterEach(() => vi.unstubAllGlobals());
const reply = {
	ticket: null,
	expiresAt: null,
	pending: false,
	worksiteId: null,
	safetyNumber: null,
	preview: null
};
const status = {
	worksiteId: 'selected',
	mode: 'always_available_dropbox',
	lifecycleState: 'active',
	epoch: 2,
	lastSyncedAt: 1_700_000_000,
	deviceId: 'dev-a',
	deviceName: 'Kitchen laptop',
	peers: [
		{
			deviceId: 'dev-a',
			deviceName: 'Kitchen laptop',
			thisComputer: true,
			lastSeenAt: null,
			reachable: false
		}
	],
	revokedPeers: [{ deviceId: 'dev-old', deviceName: 'Old laptop' }],
	invites: [
		{
			inviteId: 'a'.repeat(32),
			target: 'peer@example.test',
			requester: 'dev-b',
			requesterName: 'Sam’s laptop',
			safetyNumber: '123 456',
			ticket: null,
			expiresAt: 1_700_086_400
		}
	],
	confirmed: [],
	queued: 0,
	missingHistory: false,
	confirmedAt: null,
	uploadedAt: null,
	review: null,
	needsSetup: false,
	needsUpdate: false,
	conflictBranches: [
		{
			canAdopt: true,
			branchId: 'b'.repeat(64),
			safetyNumber: '654 321',
			signerDeviceId: 'dev-a',
			signerDeviceName: 'Kitchen laptop',
			revokedDeviceIds: ['dev-old'],
			revokedDeviceNames: ['Old laptop']
		}
	],
	pending: false,
	retrying: false
};
const account = {
	configured: true,
	accountId: 'dbid:a',
	email: 'organizer@example.test',
	deviceName: 'Kitchen laptop',
	worksites: [
		{
			worksiteId: 'selected',
			mode: 'always_available_dropbox',
			lifecycleState: 'active',
			activeCount: 2,
			pendingRequests: 1
		}
	]
};

it('sends the typed approval for the selected Worksite', async () => {
	stubStorage();
	storeActiveWorksiteId('selected');
	const fetch = vi.fn().mockResolvedValue(jsonResponse(reply));
	vi.stubGlobal('fetch', fetch);
	const command = { action: 'approve', inviteId: 'a'.repeat(32) } as const;
	await syncAction(command);
	expect(fetch.mock.calls[0][0]).toBe('/api/sync');
	const init = fetch.mock.calls[0][1] as RequestInit;
	expect(new Headers(init.headers).get('x-wobble-worksite')).toBe('selected');
	expect(init.body).toBe(JSON.stringify(command));
});
it('decodes expanded status and account bodies', async () => {
	const fetch = vi
		.fn()
		.mockResolvedValueOnce(jsonResponse(status))
		.mockResolvedValueOnce(jsonResponse(account));
	vi.stubGlobal('fetch', fetch);
	expect((await syncStatus()).peers[0].deviceName).toBe('Kitchen laptop');
	expect((await syncAccount()).email).toBe('organizer@example.test');
});
it('refuses incomplete account and status bodies', async () => {
	vi.stubGlobal(
		'fetch',
		vi.fn().mockImplementation(async () => jsonResponse({ mode: 'off' }))
	);
	await expect(syncAccount()).rejects.toThrow('sync_invalid_response');
	await expect(syncStatus()).rejects.toThrow('sync_invalid_response');
});
it('reports older unstripped copies alongside the erase receipt', async () => {
	vi.stubGlobal(
		'fetch',
		vi
			.fn()
			.mockResolvedValue(jsonResponse({ safetyCopyPath: 'new', unstrippedSafetyCopies: ['old'] }))
	);
	const receive = vi.fn();
	expect(await eraseAllData(receive)).toBe('new');
	expect(receive).toHaveBeenCalledWith(['old']);
});
