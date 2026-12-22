import { expect } from '../fixtures.ts';
import type { CoreScenario } from '../owned-shim.ts';
import { appReady } from '../page-ready.ts';

/**
 * Configuration's Sync review: two computers each removed the other, so sharing is paused
 * until the organizer picks a group. The shim's fixture mode stands in for the other
 * computer; nothing leaves this one.
 */
export const scenario: CoreScenario = {
	path: '/configuration#sync',
	shimEnv: { WOBBLE_SYNC_FIXTURE: '1' },

	async build(request) {
		const post = async (path: string, data?: unknown) => {
			const reply = await request.post(path, { data });
			expect(reply.ok(), await reply.text()).toBeTruthy();
		};
		await post('/api/workers', [{ name: 'Sample Worker One' }, { name: 'Sample Worker Two' }]);
		await post('/api/sync', { action: 'enable', mode: 'direct_arti' });
		await post('/api/sync/fixture?peer_conflict_halted');
		// An edit made while paused, which choosing a group has to keep.
		await post('/api/workers', { name: 'Private edit' });
	},

	async shows(page, timeout = 60_000) {
		await expect(page.locator('[data-conflict-branch]')).toHaveCount(2, { timeout });
		await appReady(page);
	}
};
