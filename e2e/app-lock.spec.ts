import { expect } from '@playwright/test';
import { test } from './font.ts';
import { createWorker } from './api.ts';
import { ownedShim } from './owned-shim.ts';
import { call, waitForCall } from './calls.ts';

const passphrase = '  exact lock fixture passphrase  ';

test('app lock covers dialogs and page, blocks shortcuts and core calls, and preserves unsaved work', async ({
	page,
	playwright
}) => {
	const app = await ownedShim(playwright.request);
	try {
		await app.start();
		await page.goto(`${app.url}/configuration`);

		// Create encrypted storage with a passphrase containing leading/trailing spaces.
		await page.getByLabel('Passphrase', { exact: true }).fill(passphrase);
		await page.getByLabel('Confirm passphrase', { exact: true }).fill(passphrase);
		const created = waitForCall(page, 'createData');
		await page.getByRole('button', { name: 'Create passphrase', exact: true }).click();
		expect((await created).status()).toBe(200);

		// Seed a named Worksite and a Worker with synthetic data.
		expect((await call(app.request, 'createWorksite')).ok()).toBe(true);
		expect((await call(app.request, 'changeWorksite', { name: 'North Plant' })).status()).toBe(200);
		const dataset = (await (await call(app.request, 'loadDataset')).json()) as {
			attributes: { id: string; kind: string }[];
		};
		const blankAttributes = Object.fromEntries(
			dataset.attributes.map((attribute) => [attribute.id, attribute.kind === 'category' ? '' : []])
		);
		await createWorker(app.request, {
			name: 'Ada Example',
			email: 'ada@example.test',
			attributes: blankAttributes
		});

		await page.goto(`${app.url}/configuration`);
		await expect(page.getByRole('heading', { name: 'Configuration' })).toBeVisible();

		// Make an unsaved Configuration change (add an attribute without saving).
		await page.getByRole('button', { name: /add attribute/i }).click();
		await page.getByLabel('Display name').fill('Crew');
		await page.getByRole('button', { name: 'Add attribute', exact: true }).click();
		const saveButton = page.locator('button[data-save-all]');
		await expect(saveButton).toBeEnabled();

		// Open a dialog containing the Worksite name on top of the dirty page.
		await page.getByRole('button', { name: 'Delete Worksite', exact: true }).click();
		const underlyingDialog = page.locator('[role="alertdialog"]');
		await expect(underlyingDialog).toBeVisible();
		await expect(underlyingDialog).toContainText('North Plant');
		const dialogBox = await underlyingDialog.boundingBox();
		expect(dialogBox).not.toBeNull();

		// Press Cmd+L (macOS) or Ctrl+L (Linux) from inside the open dialog.
		const modifier = (await page.evaluate(() => /Mac/i.test(navigator.platform)))
			? 'Meta'
			: 'Control';
		const lockedCall = waitForCall(page, 'lock');
		await page.keyboard.press(`${modifier}+l`);
		expect((await lockedCall).status()).toBe(200);

		const cover = page.locator('[data-app-lock-cover]');
		await expect(cover).toBeVisible();
		await expect(page).toHaveTitle('Wobble');

		// The open dialog must be behind the cover (pointer hit-test lands on the cover).
		const hitInsideCover = await page.evaluate(
			({ x, y }) => {
				const hit = document.elementFromPoint(x, y);
				const coverEl = document.querySelector('[data-app-lock-cover]');
				return Boolean(hit && coverEl && (hit === coverEl || coverEl.contains(hit)));
			},
			{
				x: dialogBox!.x + dialogBox!.width / 2,
				y: dialogBox!.y + dialogBox!.height / 2
			}
		);
		expect(hitInsideCover).toBe(true);

		// Sensitive names are absent from the accessibility tree while locked.
		const tree = await page.locator('body').ariaSnapshot();
		expect(tree).not.toContain('North Plant');
		expect(tree).not.toContain('Ada Example');

		// Core refuses data requests while locked and bootStatus reports locked.
		expect((await call(app.request, 'loadDataset')).status()).toBe(423);
		expect((await call(app.request, 'readSettings')).status()).toBe(423);
		const bootWhileLocked = await (await call(app.request, 'bootStatus')).json();
		expect(bootWhileLocked.state).toBe('locked');
		expect(bootWhileLocked.appLocked).toBe(true);

		// Tabbing stays inside the lock cover.
		for (let i = 0; i < 6; i++) {
			await page.keyboard.press('Tab');
			const focusedInCover = await page.evaluate(() => {
				const active = document.activeElement;
				const coverEl = document.querySelector('[data-app-lock-cover]');
				return Boolean(active && coverEl && coverEl.contains(active));
			});
			expect(focusedInCover).toBe(true);
		}

		// App shortcuts and Escape do nothing while locked.
		await page.keyboard.press(`${modifier}+1`);
		await page.keyboard.press(`${modifier}+,`);
		await page.keyboard.press('Escape');
		await expect(page).toHaveURL(/\/configuration$/);
		await expect(cover).toBeVisible();

		// Quit while locked with unsaved changes stays locked and does not show the unsaved dialog.
		const exited = await page.evaluate(() => {
			let didExit = false;
			const onExit = () => {
				didExit = true;
			};
			window.addEventListener('wobble:exit-requested', onExit, { once: true });
			window.dispatchEvent(new Event('wobble:quit-requested'));
			window.removeEventListener('wobble:exit-requested', onExit);
			return didExit;
		});
		expect(exited).toBe(false);
		await expect(cover).toContainText('Unlock Wobble before quitting');
		await expect(page.getByRole('alertdialog')).toHaveCount(0);

		// Wrong passphrase (including trimmed spaces) stays locked.
		const lockInput = cover.getByLabel('Passphrase', { exact: true });
		await lockInput.fill(passphrase.trim());
		await cover.getByRole('button', { name: 'Unlock', exact: true }).click();
		await expect(cover.getByRole('alert')).toContainText('did not unlock');
		await expect(cover).toBeVisible();

		// Exact passphrase unlocks in place with the dialog and unsaved change still there, no error banner.
		await lockInput.fill(passphrase);
		const unlockedCall = waitForCall(page, 'unlockApp');
		await cover.getByRole('button', { name: 'Unlock', exact: true }).click();
		expect((await unlockedCall).status()).toBe(200);

		await expect(cover).toBeHidden();
		await expect(page).toHaveURL(/\/configuration$/);
		await expect(underlyingDialog).toBeVisible();
		await expect(saveButton).toBeEnabled();
		await expect(page.locator('[role="alert"]')).toHaveCount(0);

		// Close the dialog, navigate to Settings (discarding the draft), and verify Lock now + reload.
		await page.keyboard.press('Escape');
		await expect(underlyingDialog).toBeHidden();
		await page.getByRole('link', { name: 'Settings', exact: true }).click();
		await page.getByRole('button', { name: 'Discard and leave' }).click();
		await expect(page.getByRole('heading', { name: 'Security' })).toBeVisible();
		const lockFromSettings = waitForCall(page, 'lock');
		await page.getByRole('button', { name: 'Lock now', exact: true }).click();
		expect((await lockFromSettings).status()).toBe(200);
		await expect(cover).toBeVisible();

		// Reloading while locked shows the lock screen with no data, and exact passphrase unlocks.
		await page.reload();
		await expect(page.getByRole('heading', { name: 'Unlock Wobble' })).toBeVisible();
		await expect(page.getByText('North Plant')).toHaveCount(0);
		await page.getByLabel('Passphrase', { exact: true }).fill(passphrase);
		await page.getByRole('button', { name: 'Unlock', exact: true }).click();
		await expect(page.getByRole('heading', { name: 'Security' })).toBeVisible();
	} finally {
		await app.stop();
	}
});
