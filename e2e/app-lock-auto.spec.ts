import { expect } from '@playwright/test';
import { test } from './font.ts';
import { ownedShim } from './owned-shim.ts';
import { call, waitForCall } from './calls.ts';

const passphrase = '  auto lock synthetic passphrase  ';

test('idle auto-lock warns at 30s, ignores pointer movement, cancels on deliberate input, and locks on wall-clock jump', async ({
	page,
	playwright
}) => {
	const app = await ownedShim(playwright.request);
	try {
		await app.start();
		await page.clock.install({ time: new Date('2026-06-01T12:00:00Z') });
		await page.goto(`${app.url}/settings`);

		// Create encrypted storage.
		await page.getByLabel('Passphrase', { exact: true }).fill(passphrase);
		await page.getByLabel('Confirm passphrase', { exact: true }).fill(passphrase);
		const created = waitForCall(page, 'createData');
		await page.getByRole('button', { name: 'Create passphrase', exact: true }).click();
		expect((await created).status()).toBe(200);
		await expect(page.getByRole('heading', { name: 'Security' })).toBeVisible();

		const cover = page.locator('[data-app-lock-cover]');
		const warning = page.locator('[data-idle-lock-warning]');

		// Off (default) never warns or locks even after an hour.
		await page.clock.fastForward(60 * 60 * 1000);
		await expect(warning).toHaveCount(0);
		await expect(cover).toBeHidden();

		// Set Lock after to 1 minute.
		await page.getByRole('combobox', { name: 'Lock after' }).click();
		await page.getByRole('option', { name: '1 minute', exact: true }).click();
		await expect(page.getByRole('combobox', { name: 'Lock after' })).toContainText('1 minute');

		// 29s elapsed -> no warning yet.
		await page.clock.runFor(29_000);
		await expect(warning).toHaveCount(0);

		// 30s elapsed (30s remaining) -> warning appears with countdown and Stay unlocked button.
		await page.clock.runFor(1_500);
		await expect(warning).toBeVisible();
		await expect(warning).toContainText(/Locking in \d+s/);

		// Plain pointer movement must NOT cancel the warning.
		await page.mouse.move(120, 120);
		await page.mouse.move(240, 240);
		await page.clock.runFor(1_000);
		await expect(warning).toBeVisible();

		// Clicking Stay unlocked cancels the warning and resets the timer.
		await warning.getByRole('button', { name: 'Stay unlocked', exact: true }).click();
		await expect(warning).toHaveCount(0);

		// Advance 31s -> warning returns.
		await page.clock.runFor(31_000);
		await expect(warning).toBeVisible();

		// A key press cancels the warning and resets the timer.
		await page.keyboard.press('Shift');
		await expect(warning).toHaveCount(0);

		// Advance to the full 60s limit -> warning appears, then locks automatically at the limit.
		await page.clock.runFor(35_000);
		await expect(warning).toBeVisible();
		const autoLocked = waitForCall(page, 'lock');
		await page.clock.runFor(26_000);
		expect((await autoLocked).status()).toBe(200);
		await expect(cover).toBeVisible();
		await expect(warning).toHaveCount(0);

		// Unlock again.
		await cover.getByLabel('Passphrase', { exact: true }).fill(passphrase);
		const unlocked = waitForCall(page, 'unlockApp');
		await cover.getByRole('button', { name: 'Unlock', exact: true }).click();
		expect((await unlocked).status()).toBe(200);
		await expect(cover).toBeHidden();

		// Wall-clock jump past the limit while hidden (no interval ticks): locks as soon as the
		// window comes back.
		const currentMs = await page.evaluate(() => Date.now());
		await page.clock.pauseAt(currentMs + 1_000);
		await page.clock.setSystemTime(currentMs + 2 * 60 * 60 * 1000);
		await expect(cover).toBeHidden();
		await page.evaluate(() => {
			window.dispatchEvent(new Event('focus'));
		});
		await expect(cover).toBeVisible({ timeout: 2000 });

		// Core refused data calls after wall-clock lock.
		expect((await call(app.request, 'readSettings')).status()).toBe(423);
	} finally {
		await app.stop();
	}
});
