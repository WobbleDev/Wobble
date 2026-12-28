import { expect } from '../fixtures.ts';
import { appReady } from '../page-ready.ts';
import { call } from '../calls.ts';
import type { Scenario } from './workers-filtered.ts';

/**
 * Settings preferences: opens the Settings view against a disposable worksite with all
 * thirteen preference wells mounted and fonts settled, for verifying appearance, text size,
 * contrast, and localization profiles.
 */
export const scenario: Scenario = {
	path: '/settings',

	async build(request) {
		const imported = await call(request, 'importWorkers', [
			{ name: 'Ada Lovelace' },
			{ name: 'Grace Hopper' }
		]);
		expect(imported.ok(), await imported.text()).toBeTruthy();
	},

	async shows(page, timeout = 60_000) {
		await expect(page.locator('[data-well]')).toHaveCount(13, { timeout });
		await expect(page.locator('#about dl dt')).toHaveCount(4, { timeout });
		await appReady(page);
		await page.evaluate(() => document.fonts.ready);
	}
};
