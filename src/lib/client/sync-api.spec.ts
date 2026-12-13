import { afterEach, expect, it, vi } from 'vitest';
import { jsonResponse, stubStorage } from '#lib/testing/http.ts';
import { syncStatus, syncAccount, syncAction } from './sync-api.ts';
import { eraseAllData } from './data-api.ts';
import { storeActiveWorksiteId } from './active-worksite-storage.ts';

afterEach(() => vi.unstubAllGlobals());
it('sends the typed approval for the selected Worksite', async () => {
	stubStorage();
	storeActiveWorksiteId('selected');
	const fetch = vi
		.fn()
		.mockResolvedValue(
			jsonResponse({ ticket: null, expiresAt: null, worksiteId: null, pending: false })
		);
	vi.stubGlobal('fetch', fetch);
	const command = { action: 'approve', inviteId: 'a'.repeat(32) } as const;
	await syncAction(command);
	expect(fetch.mock.calls[0][0]).toBe('/api/sync');
	const init = fetch.mock.calls[0][1] as RequestInit;
	expect(new Headers(init.headers).get('x-wobble-worksite')).toBe('selected');
	expect(init.body).toBe(JSON.stringify(command));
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
