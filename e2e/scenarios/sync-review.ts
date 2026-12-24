import { expect } from '../fixtures.ts';
import type { CoreScenario } from '../owned-shim.ts';
import { appReady } from '../page-ready.ts';
import { call, type CallName, type CallOptions } from '../calls.ts';

/**
 * Configuration's Sync review: two computers each removed the other, so sharing is paused
 * until the organizer picks a group. The shim's fixture mode stands in for the other
 * computer; nothing leaves this one.
 */
export const scenario: CoreScenario = {
	path: '/configuration#sync',
	shimEnv: { WOBBLE_SYNC_FIXTURE: '1' },

	async build(request) {
		const send = async (name: CallName, data?: unknown, options?: CallOptions) => {
			const reply = await call(request, name, data, options);
			expect(reply.ok(), await reply.text()).toBeTruthy();
		};
		await send('importWorkers', [{ name: 'Sample Worker One' }, { name: 'Sample Worker Two' }]);
		await send('sync', { action: 'enable', mode: 'direct_arti' });
		await send('syncFixture', undefined, { query: 'peer_conflict_halted' });
		// An edit made while paused, which choosing a group has to keep.
		await send('createWorker', { name: 'Private edit' });
	},

	async shows(page, timeout = 60_000) {
		await expect(page.locator('[data-conflict-branch]')).toHaveCount(2, { timeout });
		await appReady(page);
	}
};
