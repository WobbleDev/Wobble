import { expect } from '@playwright/test';
import { test } from './font.ts';
import { createWorker } from './api.ts';
import { ownedShim } from './owned-shim.ts';
import { call, onCall, waitForCall } from './calls.ts';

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

test('a lock keeps open record editors as they are and keeps what was just typed', async ({
	page,
	playwright
}) => {
	const app = await ownedShim(playwright.request);
	try {
		await app.start();
		await page.setViewportSize({ width: 1440, height: 900 });
		await page.goto(`${app.url}/workers`);
		await page.getByLabel('Passphrase', { exact: true }).fill(passphrase);
		await page.getByLabel('Confirm passphrase', { exact: true }).fill(passphrase);
		const created = waitForCall(page, 'createData');
		await page.getByRole('button', { name: 'Create passphrase', exact: true }).click();
		expect((await created).status()).toBe(200);
		expect((await call(app.request, 'createWorksite')).ok()).toBe(true);
		expect((await call(app.request, 'importWorkers', [{ name: 'Ada Example' }])).ok()).toBe(true);
		const dataset = (await (await call(app.request, 'loadDataset')).json()) as {
			workers: { id: string }[];
		};
		const id = dataset.workers[0].id;
		await page.goto(`${app.url}/workers`);

		let edits = 0;
		await onCall(page, 'editWorker', (route) => {
			edits += 1;
			return route.fallback();
		});

		await page
			.getByRole('row', { name: /Ada Example/ })
			.getByRole('gridcell', { name: /^Name for Ada/ })
			.click();
		// A slow read of the stored draft: typing that lands meanwhile is saved only after it
		// answers, which is where a lock could once get in ahead of the save.
		let slowRead = true;
		await onCall(page, 'readDraft', async (route) => {
			if (slowRead) await new Promise((done) => setTimeout(done, 500));
			return route.fallback();
		});
		const panel = page.getByTestId('record-panel');
		const sent: string[] = [];
		for (const name of ['saveDraft', 'lock'] as const) {
			await onCall(page, name, (route) => {
				sent.push(name);
				return route.fallback();
			});
		}
		const cover = page.locator('[data-app-lock-cover]');
		const lockInput = cover.getByLabel('Passphrase', { exact: true });
		const unlock = async () => {
			// The press is the point: an open editor behind the cover must not take it as
			// a click away, and save.
			await lockInput.click();
			await lockInput.fill(passphrase);
			await page.keyboard.press('Enter');
			await expect(cover).toBeHidden();
		};

		// Lock at once after typing, inside the autosave's second.
		await panel.getByRole('button', { name: 'Edit email' }).click();
		const email = panel.getByRole('textbox', { name: 'Email' });
		const sentEmail = waitForCall(page, 'saveDraft');
		await email.fill('ada.typed@example.test');
		await page.evaluate(() => window.dispatchEvent(new Event('wobble:lock-requested')));
		await expect(cover).toBeVisible();
		// Unlock only once the draft has been sent: without that, the autosave that was due
		// could simply run after unlocking and hide a lost one.
		await sentEmail;
		// Sent ahead of the lock, so it is stored even if the app is quit while locked.
		await expect.poll(() => sent.slice(0, 2)).toEqual(['saveDraft', 'lock']);
		await unlock();
		await expect(email).toHaveValue('ada.typed@example.test');
		await expect(page.locator('[role="alert"]')).toHaveCount(0);
		await expect
			.poll(async () => (await call(app.request, 'readDraft', undefined, { id })).text())
			.toContain('ada.typed@example.test');
		await panel.getByRole('button', { name: 'Cancel' }).click();
		slowRead = false;

		// The Name editor is a popover, with its own way of seeing a click away.
		await panel.getByRole('button', { name: /edit name/i }).click();
		const name = page.locator('[data-overlay-kind="popover"]').getByRole('textbox');
		const refused = waitForCall(page, 'saveDraft');
		await name.fill('Ada Typed');

		// The Mac locked: the core first, then the page is told.
		expect((await call(app.request, 'lock')).status()).toBe(200);
		await page.evaluate(() => window.dispatchEvent(new Event('wobble:system-locked')));
		await expect(cover).toBeVisible();
		// The autosave comes due behind the cover and the core refuses it.
		await refused;
		await unlock();
		await expect(name).toHaveValue('Ada Typed');
		await expect(page.locator('[role="alert"]')).toHaveCount(0);
		await expect
			.poll(async () => (await call(app.request, 'readDraft', undefined, { id })).text())
			.toContain('Ada Typed');
		expect(edits).toBe(0);
	} finally {
		await app.stop();
	}
});
