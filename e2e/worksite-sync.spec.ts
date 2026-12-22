import { test, expect } from './fixtures.ts';
import type { Page } from '@playwright/test';
import { activeWorksiteHeaderName } from './api.ts';
import { appReady } from './page-ready.ts';
import { scenario as syncReview } from './scenarios/sync-review.ts';

// The test Worksites are separate, but the Dropbox account belongs to the
// installation. Relinking during recovery must not disconnect a neighbouring
// test in the middle of reading Settings. Each test still runs independently.
test.describe.configure({ mode: 'default' });
test.use({ viewport: { width: 1440, height: 900 } });
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });

/** Picks another Worksite in the switcher and waits until the switch has opened Overview. */
async function switchWorksite(page: Page, from: string, to: { id: string; name: string }) {
	await page.getByRole('button', { name: `Active Worksite: ${from}` }).click();
	await page.getByRole('menuitem').filter({ hasText: to.name }).click();
	// The stored id changes before that navigation ends, and WebKit fails a `page.goto` that
	// the unfinished navigation interrupts.
	await expect(page).toHaveURL(/\/overview$/);
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.toBe(to.id);
}

test('link, enable, invite, preview, join, rename, turn off and unlink', async ({
	page,
	request,
	context,
	browserName
}) => {
	// WebKit has no clipboard permission to grant (Unknown permission: clipboard-write) and
	// copies on a click without one.
	if (browserName === 'chromium') {
		await context.grantPermissions(['clipboard-read', 'clipboard-write']);
	}
	await request.post('/api/sync', { data: { action: 'unlink' } });
	// The computer's name belongs to the installation too, and this test changes it below.
	expect(
		(
			await request.post('/api/sync', { data: { action: 'renameDevice', name: 'This computer' } })
		).ok()
	).toBe(true);
	await page.goto('/configuration#sync');
	await appReady(page);

	// Per-Worksite sync lives in Configuration, not Settings.
	await expect(page.locator('#sync')).toBeVisible();
	await page.getByRole('radio', { name: /Always-Available Sync/ }).check();
	await expect(page.getByText(/Full Dropbox access/)).toBeVisible();
	await button(page, 'Link Dropbox & enable').click();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();
	await expect(page.getByText(/Epoch 1/)).toBeVisible();

	// Invite dialog requires a Dropbox email and renders a QR code + ticket.
	await button(page, 'Invite coworker').click();
	const dialog = page.getByRole('dialog', { name: 'Invite coworker' });
	await expect(button(page, 'Create invite')).toBeDisabled();
	await dialog.getByLabel('Coworker’s Dropbox email').fill('peer@example.test');
	await button(page, 'Create invite').click();
	const ticket = dialog.getByLabel('Invitation code', { exact: true });
	await expect(ticket).toHaveValue(/^wobble-invite:\/\//);
	await expect(dialog.locator('svg[role="img"]')).toBeVisible();
	await dialog.getByRole('button', { name: 'Copy', exact: true }).click();
	await expect(dialog.getByRole('status').filter({ hasText: 'Copied' })).toHaveCount(1);
	const inviteTicket = await ticket.inputValue();
	await page.keyboard.press('Escape');

	// Open invite survives a reload and can be copied.
	await page.reload();
	await appReady(page);
	await expect(page.locator('[data-open-invite]').first()).toBeVisible();
	await expect(
		page.locator('[data-open-invite]').first().getByRole('button', { name: 'Copy' })
	).toBeVisible();

	// Join dialog previews the ticket locally, shows a Safety Number and checks approval.
	await page.getByRole('button', { name: 'Join another Worksite…' }).click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	const originalDialogHandle = await joinDialog.elementHandle();
	expect(originalDialogHandle).not.toBeNull();
	if (!originalDialogHandle) throw new Error('Join dialog handle was null');
	await joinDialog.getByLabel('Paste invitation code').fill(inviteTicket);
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText('My Worksite');
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText('This computer');
	await joinDialog.getByRole('button', { name: 'Request access', exact: true }).click();
	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();
	await expect(joinDialog.locator('[data-safety-number]')).toHaveText(/^\d{3} \d{3}$/);
	const old = await page.evaluate(() => localStorage.getItem('wobble.active-worksite-id'));
	const joined = page.waitForResponse(
		(response) =>
			response.url().endsWith('/api/sync') &&
			response.request().method() === 'POST' &&
			(response.request().postData() ?? '').includes('"join"')
	);
	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	const reply = await (await joined).json();
	expect(reply.pending).toBe(false);
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.not.toBe(old);
	// C / 9.07: the single shell-owned join dialog stays mounted across Worksite activation.
	await expect(page.getByRole('dialog')).toHaveCount(1);
	await expect(joinDialog).toBeVisible();
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);
	await expect(joinDialog.getByRole('button', { name: 'Done', exact: true })).toBeVisible();
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);
	await joinDialog.getByRole('button', { name: 'Done', exact: true }).click();
	await expect(joinDialog).toBeHidden();
	await originalDialogHandle.dispose();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();

	// Inline rename of this computer.
	await button(page, 'Rename this computer').click();
	const rename = page.getByRole('textbox', { name: 'Computer name' });
	await rename.fill('Kitchen laptop');
	await button(page, 'Save name').click();
	await expect(page.getByText('Kitchen laptop', { exact: true }).first()).toBeVisible();

	// Turn off sync with confirmation.
	await button(page, 'Turn off sync').click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Turn off sync' }).click();
	await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();

	// Settings → Privacy still owns the computer-wide Dropbox account.
	await page.goto('/settings#privacy');
	await appReady(page);
	await expect(page.locator('#prv-dropbox')).toContainText('fixture@example.test');
	await expect(page.locator('#prv-dropbox')).toContainText('Used by');
	await button(page, 'Unlink Dropbox').click();
	const unlink = page.getByRole('alertdialog');
	await expect(unlink).toContainText('Local data stays safe');
	await unlink.getByRole('button', { name: 'Unlink Dropbox' }).click();
	await expect(button(page, 'Link Dropbox')).toBeVisible();
});

for (const [state, message] of [
	['disconnected_after_restore', 'copy is disconnected'],
	['peer_conflict_halted', 'paused'],
	['revoked', 'This device was removed']
] as const) {
	test('resolve ' + state, async ({ page, request }) => {
		if (state === 'peer_conflict_halted') {
			await syncReview.build(request);
		} else {
			expect(
				(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
			).toBe(true);
			expect((await request.post('/api/sync/fixture?' + state)).ok()).toBe(true);
		}
		await page.goto('/configuration#sync');
		await appReady(page);
		await expect(page.getByRole('alert').filter({ hasText: message }).first()).toBeVisible();
		if (state === 'revoked') {
			await button(page, 'Keep local copy').click();
			await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();
		} else if (state === 'peer_conflict_halted') {
			const branches = page.locator('[data-conflict-branch]');
			await expect(branches).toHaveCount(2);
			await expect(branches.first().locator('[data-safety-number]')).toHaveText(/^\d{3} \d{3}$/);
			await expect(branches.first()).toContainText('revoked');
			await expect(branches.last().getByRole('button')).toHaveCount(0);
			await branches
				.first()
				.getByRole('button', { name: /Keep Branch A/ })
				.click();
			await page
				.getByRole('alertdialog')
				.getByRole('button', { name: 'Resume sharing with this group' })
				.click();
			await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();
		} else {
			await button(page, 'Keep local only').click();
			await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();
		}
	});
}

test('found a separate Direct group from a restored Worksite without losing Workers', async ({
	page,
	request,
	activeWorksite
}) => {
	await request.post('/api/workers', { data: [{ name: 'Local Organizer' }] });
	await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } });
	await request.post('/api/sync/fixture?disconnected_after_restore');
	await page.goto('/configuration#sync');
	await appReady(page);
	await button(page, 'Start a new synced Worksite').click();
	await page.getByRole('radio', { name: /Direct Sync/ }).check();
	await expect(page.getByText(/No cloud account/)).toBeVisible();
	await button(page, 'Enable Direct Sync').click();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.not.toBe(activeWorksite.id);
	await page.getByRole('link', { name: 'Workers', exact: true }).first().click();
	await expect(page.getByRole('row', { name: /Local Organizer/ })).toBeVisible();
});

test('remote row appears while the open Worker draft and stored draft survive', async ({
	page,
	request,
	activeWorksite
}) => {
	await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } });
	await request.post('/api/workers', { data: [{ name: 'Draft Keeper' }] });
	const { workers } = (await (await request.get('/api/dataset')).json()) as {
		workers: { id: string }[];
	};
	await page.goto('/workers');
	await appReady(page);
	await page
		.getByRole('gridcell', { name: 'Name for Draft Keeper: Draft Keeper', exact: true })
		.click();
	const panel = page.getByTestId('record-panel');
	await panel.getByRole('button', { name: 'Edit email' }).click();
	const email = panel.getByLabel('Email', { exact: true });
	await email.fill('draft@example.test');
	const draft = async () =>
		(
			(await (await request.get('/api/worker-drafts/' + workers[0].id)).json()) as {
				draft: unknown;
			}
		).draft;
	await expect.poll(draft).not.toBeNull();
	const before = await draft();
	await request.post('/api/workers', { data: [{ name: 'Incoming Worker' }] });
	await page.evaluate(
		(id) =>
			window.dispatchEvent(
				new CustomEvent('wobble://sync-updated', {
					detail: { worksiteId: id, lifecycleState: 'active' }
				})
			),
		activeWorksite.id
	);
	await expect(page.getByRole('row', { name: /Incoming Worker/ })).toBeVisible();
	await expect(email).toHaveValue('draft@example.test');
	expect(await draft()).toEqual(before);
});

test('settings search shows sync signpost for sync queries without matching restore', async ({
	page
}) => {
	await page.goto('/settings');
	await appReady(page);
	const search = page.getByRole('searchbox', { name: 'Search settings' });
	await search.fill('restore');
	await expect(page.getByTestId('settings-sync-signpost')).toBeHidden();
	await search.fill('sync');
	const signpost = page.getByTestId('settings-sync-signpost');
	await expect(signpost).toBeVisible();
	await signpost.getByRole('link', { name: 'Open Configuration → Sync' }).click();
	await expect(page).toHaveURL(/\/configuration#sync$/);
});

test('Settings Privacy Used by badge switches Active Worksite and opens Configuration Sync', async ({
	page,
	request,
	context,
	activeWorksite
}) => {
	const linked = await request.post('/api/sync', { data: { action: 'link' } });
	expect(linked.ok()).toBe(true);
	const enabled = await request.post('/api/sync', {
		data: { action: 'enable', mode: 'always_available_dropbox' }
	});
	expect(enabled.ok()).toBe(true);
	const created = await request.post('/api/worksite');
	expect(created.status()).toBe(201);
	const { worksite: second } = (await created.json()) as {
		worksite: { id: string; name: string };
	};

	await page.goto('/workers');
	await appReady(page);
	await switchWorksite(page, activeWorksite.name, second);

	// Clear pinned header from initial fixture setup so switching back from Settings persists cleanly.
	await context.setExtraHTTPHeaders({});
	await page.goto('/settings#privacy');
	await appReady(page);

	const badge = page.locator(`[data-dropbox-used-by="${activeWorksite.id}"]`);
	await expect(badge).toBeVisible();
	await expect(badge).toContainText(activeWorksite.name);
	await expect(page.locator(`[data-dropbox-used-by="${second.id}"]`)).toHaveCount(0);
	await badge.click();
	await expect(page).toHaveURL(/\/configuration#sync$/);
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.toBe(activeWorksite.id);
});

test('restored replace join with unlinked Dropbox links then replaces without missing-account error', async ({
	page,
	request,
	context,
	activeWorksite
}) => {
	const linked = await request.post('/api/sync', { data: { action: 'link' } });
	expect(linked.ok()).toBe(true);
	const enabled = await request.post('/api/sync', {
		data: { action: 'enable', mode: 'always_available_dropbox' }
	});
	expect(enabled.ok()).toBe(true);
	const invited = await request.post('/api/sync', {
		data: { action: 'invite', target: 'peer@example.test' }
	});
	expect(invited.ok()).toBe(true);
	const { ticket } = (await invited.json()) as { ticket: string };

	const created = await request.post('/api/worksite');
	expect(created.status()).toBe(201);
	const { worksite: second } = (await created.json()) as {
		worksite: { id: string; name: string };
	};

	await page.goto('/workers');
	await appReady(page);
	await switchWorksite(page, activeWorksite.name, second);

	await context.setExtraHTTPHeaders({ [activeWorksiteHeaderName]: second.id });
	expect(
		(
			await context.request.post('/api/sync', {
				data: { action: 'enable', mode: 'always_available_dropbox' }
			})
		).ok()
	).toBe(true);
	expect((await context.request.post('/api/sync/fixture?disconnected_after_restore')).ok()).toBe(
		true
	);
	expect((await context.request.post('/api/sync', { data: { action: 'unlink' } })).ok()).toBe(true);

	await page.goto('/configuration#sync');
	await appReady(page);
	await button(page, 'Reconnect via invite').click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText(activeWorksite.name);

	await joinDialog.getByRole('button', { name: 'Reconnect and replace local edits' }).click();
	await page
		.getByRole('alertdialog')
		.getByRole('button', { name: 'Reconnect and replace local edits' })
		.click();

	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();
	await expect(joinDialog.locator('[data-safety-number]')).toHaveText(/^\d{3} \d{3}$/);
	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();
});

test('navigation rail switcher shows sync subtitle, guards dirty Configuration before joining', async ({
	page,
	request,
	activeWorksite
}) => {
	await request.post('/api/workers', { data: [{ name: 'Ana' }] });
	await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } });

	await page.goto('/configuration');
	await appReady(page);

	// Sync has a single status within reach below the Worksite identity.
	await expect(page.getByTestId('sync-well').locator('[data-sync-status-label]')).toBeVisible();
	await expect(page.getByTestId('worksite-card').getByRole('button', { name: /Sync/ })).toHaveCount(
		0
	);
	await expect(page.locator('#sync')).toBeInViewport();
	await expect(page.locator('header[data-tauri-drag-region]')).toBeInViewport();
	await expect(page.getByText(/from this computer only/)).toBeVisible();

	// Switcher shows sync subtitle alongside Worker count, and guards unsaved changes on Join.
	await page.getByRole('button', { name: `Edit worksite name: ${activeWorksite.name}` }).click();
	await page.getByRole('textbox', { name: 'Worksite name' }).fill('Dirty Draft Name');
	await page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` }).click();
	const activeItem = page.getByRole('menuitem', { name: new RegExp(activeWorksite.name) });
	await expect(activeItem.locator('[data-worksite-sync-subtitle]')).toContainText('Direct Sync');
	await expect(activeItem).toHaveAccessibleDescription(/Direct Sync.*1/);

	await page.getByRole('menuitem', { name: 'Join a synced Worksite…' }).click();
	const unsavedDialog = page.getByRole('alertdialog');
	await expect(unsavedDialog).toBeVisible();
	await unsavedDialog.getByRole('button', { name: 'Discard changes and join' }).click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	await expect(joinDialog).toBeVisible();
});

test('solo delivery details open and close from the keyboard', async ({ page, request }) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	await page.goto('/workers');
	const status = page.locator('[data-mobile-sync-pill]');
	await status.press('Enter');
	await expect(page.getByText('Delivered to 0 of 0 devices')).toBeVisible();
	await page.keyboard.press('Escape');
	await expect(status).toBeFocused();
});

test('keep paused edits in a separate local Worksite from Configuration', async ({
	page,
	request
}) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	expect((await request.post('/api/sync/fixture?peer_conflict_halted')).ok()).toBe(true);
	expect((await request.post('/api/workers', { data: { name: 'Local edit' } })).ok()).toBe(true);
	await page.goto('/configuration#sync');
	await appReady(page);
	await button(page, 'Keep a separate local copy').click();
	await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();
	await page.goto('/workers');
	await expect(
		page.getByRole('gridcell', { name: 'Name for Local edit: Local edit', exact: true })
	).toBeVisible();
});

test('local Sync keeps Attributes in reach and opens from the disclosure and rail with keyboard focus', async ({
	page
}) => {
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/configuration');
	await appReady(page);
	const well = page.getByTestId('sync-well');
	const summary = well.locator('summary');
	const local = well.getByRole('radio', { name: /Local only/ });
	await expect(summary).toContainText('Local only');
	await expect(local).toBeHidden();
	await expect(page.getByTestId('add-attribute')).toBeInViewport();
	await summary.focus();
	await page.keyboard.press('Enter');
	await expect(summary).toBeFocused();
	await expect(local).toBeChecked();
	await page.keyboard.press('Tab');
	await expect(local).toBeFocused();
	const choice = well.locator('label:has(input:checked)');
	await expect(choice).toHaveCSS('outline-style', 'solid');
	await expect
		.poll(() =>
			choice.evaluate(
				(el) => getComputedStyle(el.lastElementChild!).color === getComputedStyle(el).color
			)
		)
		.toBe(true);
	await page.keyboard.press('ArrowRight');
	await expect(well.locator('[data-sync-consent]')).toBeVisible();
	await summary.click();
	await expect(local).toBeHidden();
	await page.locator('[data-rail-sync-status]').click();
	await expect(summary).toBeFocused();
	await expect(well.getByRole('radio', { name: /Always-Available Sync/ })).toBeChecked();
	await expect(well.locator('[data-sync-status-label]')).toHaveText('Local only');
	await expect(page.getByRole('heading', { name: 'Configuration', exact: true })).toBeInViewport();
});

test('unavailable Sync status offers a retry without showing local setup', async ({ page }) => {
	await page.route('**/api/sync/status', (route) =>
		route.fulfill({ status: 503, json: { message: 'unavailable' } })
	);
	await page.goto('/configuration#sync');
	await appReady(page);
	const well = page.getByTestId('sync-well');
	await expect(well.getByRole('alert')).toBeVisible();
	await expect(well.locator('input[type="radio"]')).toHaveCount(0);
	await expect(page.locator('[data-rail-sync-status]')).toHaveText('Unconfirmed');
	await page.unroute('**/api/sync/status');
	await well.getByRole('button', { name: 'Try again' }).click();
	await expect(well.getByRole('radio', { name: /Local only/ })).toBeChecked();
	await expect(well.getByRole('alert')).toHaveCount(0);
});

test('join activation failure retries without repeating join and keeps the original dialog handle', async ({
	page,
	request
}) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	const invited = await request.post('/api/sync', {
		data: { action: 'invite', target: '' }
	});
	expect(invited.ok()).toBe(true);
	const { ticket } = (await invited.json()) as { ticket: string };

	await page.goto('/configuration#sync');
	await appReady(page);

	let joinCalls = 0;
	let activateAttempts = 0;
	await page.route('**/api/sync', async (route) => {
		const postData = route.request().postData() ?? '';
		if (route.request().method() === 'POST' && postData.includes('"action":"join"')) {
			joinCalls += 1;
		}
		await route.fallback();
	});
	await page.route('**/api/worksite/active', async (route) => {
		if (route.request().method() === 'PUT') {
			activateAttempts += 1;
			if (activateAttempts === 1) {
				await route.fulfill({ status: 503, body: 'Activation unavailable' });
				return;
			}
		}
		await route.fallback();
	});

	await button(page, 'Join another Worksite…').click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	const originalDialogHandle = await joinDialog.elementHandle();
	expect(originalDialogHandle).not.toBeNull();
	if (!originalDialogHandle) throw new Error('Join dialog handle was null');

	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await expect(joinDialog.locator('[data-invite-preview]')).toBeVisible();
	await joinDialog.getByRole('button', { name: 'Request access', exact: true }).click();
	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();

	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	const retryButton = joinDialog.getByRole('button', { name: 'Try opening again', exact: true });
	await expect(retryButton).toBeVisible();
	await expect(joinDialog.getByRole('alert')).toBeVisible();
	expect(joinCalls).toBe(2);
	expect(activateAttempts).toBe(1);
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);

	await retryButton.click();
	await expect(joinDialog.getByRole('button', { name: 'Done', exact: true })).toBeVisible();
	await expect(joinDialog).toBeVisible();
	expect(joinCalls).toBe(2);
	expect(activateAttempts).toBe(2);
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);

	await joinDialog.getByRole('button', { name: 'Done', exact: true }).click();
	await expect(joinDialog).toBeHidden();
	await originalDialogHandle.dispose();
});

test('closing join dialog with delayed reply ignores the late response on reopen', async ({
	page,
	request,
	activeWorksite
}) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	const invited = await request.post('/api/sync', {
		data: { action: 'invite', target: '' }
	});
	expect(invited.ok()).toBe(true);
	const { ticket } = (await invited.json()) as { ticket: string };

	await page.goto('/configuration#sync');
	await appReady(page);

	let joinCalls = 0;
	let signalDelayedStarted!: () => void;
	const delayedStarted = new Promise<void>((resolve) => {
		signalDelayedStarted = resolve;
	});
	let releaseDelayed!: () => void;
	const delayedGate = new Promise<void>((resolve) => {
		releaseDelayed = resolve;
	});
	let delayedFinished!: () => void;
	const delayedDone = new Promise<void>((resolve) => {
		delayedFinished = resolve;
	});

	await page.route('**/api/sync', async (route) => {
		const postData = route.request().postData() ?? '';
		if (route.request().method() === 'POST' && postData.includes('"action":"join"')) {
			joinCalls += 1;
			if (joinCalls === 2) {
				const response = await route.fetch();
				signalDelayedStarted();
				await delayedGate;
				await route.fulfill({ response });
				delayedFinished();
				return;
			}
		}
		await route.fallback();
	});

	await button(page, 'Join another Worksite…').click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await expect(joinDialog.locator('[data-invite-preview]')).toBeVisible();
	await joinDialog.getByRole('button', { name: 'Request access', exact: true }).click();
	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();

	const delayedResponsePromise = page.waitForResponse(
		(response) =>
			response.url().endsWith('/api/sync') &&
			response.request().method() === 'POST' &&
			(response.request().postData() ?? '').includes('"action":"join"') &&
			joinCalls === 2
	);
	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	await delayedStarted;
	await page.keyboard.press('Escape');
	await expect(joinDialog).toBeHidden();

	// Reopen BEFORE releasing the delayed reply so it arrives during the new session.
	await button(page, 'Join another Worksite…').click();
	await expect(joinDialog).toBeVisible();
	const reopenedInput = joinDialog.getByLabel('Paste invitation code');
	await expect(reopenedInput).toBeVisible();
	await expect(reopenedInput).toHaveValue('');

	releaseDelayed();
	await delayedDone;
	const delayedResponse = await delayedResponsePromise;
	expect(delayedResponse.ok()).toBe(true);
	await delayedResponse.finished();
	await page.evaluate(
		() =>
			new Promise<void>((resolve) => {
				requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
			})
	);

	// The reopened session remains unchanged after the browser processes the late reply.
	await expect(joinDialog).toBeVisible();
	await expect(reopenedInput).toHaveValue('');
	await expect(joinDialog.getByText('Request sent', { exact: true })).toHaveCount(0);
	await expect(joinDialog.getByRole('button', { name: 'Done', exact: true })).toHaveCount(0);
	await expect(joinDialog.getByRole('alert')).toHaveCount(0);
	expect(await page.evaluate(() => localStorage.getItem('wobble.active-worksite-id'))).toBe(
		activeWorksite.id
	);
});

test('cancelling reconnect replacement keeps preview, reopening ordinary join never inherits replace, and focus returns', async ({
	page,
	request,
	context,
	activeWorksite
}) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	const invited = await request.post('/api/sync', {
		data: { action: 'invite', target: '' }
	});
	expect(invited.ok()).toBe(true);
	const { ticket } = (await invited.json()) as { ticket: string };

	const created = await request.post('/api/worksite');
	expect(created.status()).toBe(201);
	const { worksite: second } = (await created.json()) as {
		worksite: { id: string; name: string };
	};

	await page.goto('/workers');
	await appReady(page);
	await switchWorksite(page, activeWorksite.name, second);

	await context.setExtraHTTPHeaders({ [activeWorksiteHeaderName]: second.id });
	expect(
		(
			await context.request.post('/api/sync', {
				data: { action: 'enable', mode: 'direct_arti' }
			})
		).ok()
	).toBe(true);
	expect((await context.request.post('/api/sync/fixture?disconnected_after_restore')).ok()).toBe(
		true
	);

	await page.goto('/configuration#sync');
	await appReady(page);

	const reconnectButton = button(page, 'Reconnect via invite');
	// From the keyboard, as focus has to come back to it below: WebKit on macOS does not focus
	// a button on a mouse click, so after a click there is no focus on the button to give back.
	await reconnectButton.focus();
	await page.keyboard.press('Enter');
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText(activeWorksite.name);

	await joinDialog.getByRole('button', { name: 'Reconnect and replace local edits' }).click();
	const alertDialog = page.getByRole('alertdialog');
	await expect(alertDialog).toBeVisible();
	await alertDialog.getByRole('button', { name: 'Cancel', exact: true }).click();
	await expect(alertDialog).toBeHidden();
	await expect(joinDialog).toBeVisible();
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText(activeWorksite.name);

	await page.keyboard.press('Escape');
	await expect(joinDialog).toBeHidden();
	await expect(reconnectButton).toBeFocused();

	const switcher = page.locator('[data-worksite-trigger]');
	await switcher.click();
	await page.getByRole('menuitem', { name: 'Join a synced Worksite…' }).click();
	await expect(joinDialog).toBeVisible();
	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText(activeWorksite.name);
	await expect(
		joinDialog.getByRole('button', { name: 'Request access', exact: true })
	).toBeVisible();
	await expect(
		joinDialog.getByRole('button', { name: 'Reconnect and replace local edits' })
	).toHaveCount(0);
	await expect(page.getByRole('alertdialog')).toHaveCount(0);

	await page.keyboard.press('Escape');
	await expect(joinDialog).toBeHidden();
	await expect(switcher).toBeFocused();
});

// TEMPORARY probe for #428, removed before review.
for (const waitFor of ['stored id only', 'Overview open']) {
	test(`probe: leaving right after a switch, waiting for ${waitFor}`, async ({
		page,
		request,
		activeWorksite
	}) => {
		const created = await request.post('/api/worksite');
		const { worksite: second } = (await created.json()) as {
			worksite: { id: string; name: string };
		};
		await page.goto('/workers');
		await appReady(page);
		// A slow runner, made certain: Overview's code and the next document arrive late.
		await page.route('**/_app/**', async (route) => {
			await new Promise((resolve) => setTimeout(resolve, 1000));
			await route.fallback();
		});
		await page.route('**/configuration', async (route) => {
			await new Promise((resolve) => setTimeout(resolve, 3000));
			await route.fallback();
		});
		if (waitFor === 'Overview open') {
			await switchWorksite(page, activeWorksite.name, second);
		} else {
			await page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` }).click();
			await page.getByRole('menuitem').filter({ hasText: second.name }).click();
			await expect
				.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
				.toBe(second.id);
		}
		console.log(`PROBE ${waitFor}: path is ${new URL(page.url()).pathname}`);
		await page.goto('/configuration#sync');
	});
}

test('probe: link test without the computer name reset', async ({
	page,
	request,
	context,
	browserName
}) => {
	// WebKit has no clipboard permission to grant (Unknown permission: clipboard-write) and
	// copies on a click without one.
	if (browserName === 'chromium') {
		await context.grantPermissions(['clipboard-read', 'clipboard-write']);
	}
	await request.post('/api/sync', { data: { action: 'unlink' } });
	await page.goto('/configuration#sync');
	await appReady(page);

	// Per-Worksite sync lives in Configuration, not Settings.
	await expect(page.locator('#sync')).toBeVisible();
	await page.getByRole('radio', { name: /Always-Available Sync/ }).check();
	await expect(page.getByText(/Full Dropbox access/)).toBeVisible();
	await button(page, 'Link Dropbox & enable').click();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();
	await expect(page.getByText(/Epoch 1/)).toBeVisible();

	// Invite dialog requires a Dropbox email and renders a QR code + ticket.
	await button(page, 'Invite coworker').click();
	const dialog = page.getByRole('dialog', { name: 'Invite coworker' });
	await expect(button(page, 'Create invite')).toBeDisabled();
	await dialog.getByLabel('Coworker’s Dropbox email').fill('peer@example.test');
	await button(page, 'Create invite').click();
	const ticket = dialog.getByLabel('Invitation code', { exact: true });
	await expect(ticket).toHaveValue(/^wobble-invite:\/\//);
	await expect(dialog.locator('svg[role="img"]')).toBeVisible();
	await dialog.getByRole('button', { name: 'Copy', exact: true }).click();
	await expect(dialog.getByRole('status').filter({ hasText: 'Copied' })).toHaveCount(1);
	const inviteTicket = await ticket.inputValue();
	await page.keyboard.press('Escape');

	// Open invite survives a reload and can be copied.
	await page.reload();
	await appReady(page);
	await expect(page.locator('[data-open-invite]').first()).toBeVisible();
	await expect(
		page.locator('[data-open-invite]').first().getByRole('button', { name: 'Copy' })
	).toBeVisible();

	// Join dialog previews the ticket locally, shows a Safety Number and checks approval.
	await page.getByRole('button', { name: 'Join another Worksite…' }).click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	const originalDialogHandle = await joinDialog.elementHandle();
	expect(originalDialogHandle).not.toBeNull();
	if (!originalDialogHandle) throw new Error('Join dialog handle was null');
	await joinDialog.getByLabel('Paste invitation code').fill(inviteTicket);
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText('My Worksite');
	await expect(joinDialog.locator('[data-invite-preview]')).toContainText('This computer');
	await joinDialog.getByRole('button', { name: 'Request access', exact: true }).click();
	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();
	await expect(joinDialog.locator('[data-safety-number]')).toHaveText(/^\d{3} \d{3}$/);
	const old = await page.evaluate(() => localStorage.getItem('wobble.active-worksite-id'));
	const joined = page.waitForResponse(
		(response) =>
			response.url().endsWith('/api/sync') &&
			response.request().method() === 'POST' &&
			(response.request().postData() ?? '').includes('"join"')
	);
	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	const reply = await (await joined).json();
	expect(reply.pending).toBe(false);
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.not.toBe(old);
	// C / 9.07: the single shell-owned join dialog stays mounted across Worksite activation.
	await expect(page.getByRole('dialog')).toHaveCount(1);
	await expect(joinDialog).toBeVisible();
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);
	await expect(joinDialog.getByRole('button', { name: 'Done', exact: true })).toBeVisible();
	expect(
		await joinDialog.evaluate(
			(el, original) => el === original && el.isConnected,
			originalDialogHandle
		)
	).toBe(true);
	await joinDialog.getByRole('button', { name: 'Done', exact: true }).click();
	await expect(joinDialog).toBeHidden();
	await originalDialogHandle.dispose();
	await expect(page.getByText('This computer', { exact: true }).first()).toBeVisible();

	// Inline rename of this computer.
	await button(page, 'Rename this computer').click();
	const rename = page.getByRole('textbox', { name: 'Computer name' });
	await rename.fill('Kitchen laptop');
	await button(page, 'Save name').click();
	await expect(page.getByText('Kitchen laptop', { exact: true }).first()).toBeVisible();

	// Turn off sync with confirmation.
	await button(page, 'Turn off sync').click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Turn off sync' }).click();
	await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();

	// Settings → Privacy still owns the computer-wide Dropbox account.
	await page.goto('/settings#privacy');
	await appReady(page);
	await expect(page.locator('#prv-dropbox')).toContainText('fixture@example.test');
	await expect(page.locator('#prv-dropbox')).toContainText('Used by');
	await button(page, 'Unlink Dropbox').click();
	const unlink = page.getByRole('alertdialog');
	await expect(unlink).toContainText('Local data stays safe');
	await unlink.getByRole('button', { name: 'Unlink Dropbox' }).click();
	await expect(button(page, 'Link Dropbox')).toBeVisible();
});
