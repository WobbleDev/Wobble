import { test, expect } from './fixtures.ts';
import type { Page } from '@playwright/test';

test.use({ viewport: { width: 1440, height: 900 } });
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true });
test('link, enable, cancel, join, inspect devices and disable', async ({ page, request }) => {
	await request.post('/api/sync', { data: { action: 'unlink' } });
	await page.goto('/settings#sync');
	await button(page, 'Link Dropbox').click();
	await page.getByRole('radio', { name: /Always-Available Sync/ }).check();
	await button(page, 'Enable sync').click();
	await expect(page.getByText('This device', { exact: true })).toBeVisible();
	await page.getByLabel('Teammate’s Dropbox email').fill('peer@example.test');
	await button(page, 'Create invite').click();
	const ticket = page.getByLabel('Invitation code', { exact: true });
	await expect(ticket).toHaveValue(/^wobble-invite:\/\//);
	await button(page, 'Cancel invite').click();
	await expect(ticket).toHaveCount(0);
	await button(page, 'Create invite').click();
	await expect(ticket).toHaveValue(/^wobble-invite:\/\//);
	await page.getByLabel('Paste invitation code').fill(await ticket.inputValue());
	const old = await page.evaluate(() => localStorage.getItem('wobble.active-worksite-id'));
	await button(page, 'Request access').click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Request access' }).click();
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.not.toBe(old);
	await expect(page.getByText('This device', { exact: true })).toBeVisible();
	await button(page, 'Disable sync').click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Disable sync' }).click();
	await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();
	await button(page, 'Unlink Dropbox').click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Unlink Dropbox' }).click();
	await expect(button(page, 'Link Dropbox')).toBeVisible();
});
for (const [state, message] of [
	['disconnected_after_restore', 'This copy is disconnected'],
	['peer_conflict_halted', 'Sharing paused.'],
	['revoked', 'This device was removed.']
] as const) {
	test('resolve ' + state, async ({ page, request }) => {
		expect(
			(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
		).toBe(true);
		expect((await request.post('/api/sync/fixture?' + state)).ok()).toBe(true);
		if (state === 'peer_conflict_halted')
			expect((await request.post('/api/workers', { data: { name: 'Private edit' } })).ok()).toBe(
				true
			);
		await page.goto('/settings#sync');
		await expect(page.getByRole('alert').filter({ hasText: message }).first()).toBeVisible();
		if (state === 'revoked') await button(page, 'Keep local copy').click();
		else {
			await button(page, 'Review options').click();
			if (state === 'disconnected_after_restore') {
				await expect(button(page, 'Reconnect and replace local edits')).toBeVisible();
				await expect(button(page, 'Start a new synced Worksite')).toBeVisible();
			}
			await button(
				page,
				state === 'peer_conflict_halted' ? 'Keep a separate local copy' : 'Keep local only'
			).click();
		}
		await expect(page.getByRole('radio', { name: /Local only/ })).toBeChecked();
	});
}
test('solo delivery details open and close from the keyboard', async ({ page, request }) => {
	expect(
		(await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } })).ok()
	).toBe(true);
	await page.goto('/workers');
	const status = button(page, 'Waiting for teammates');
	await status.press('Enter');
	await expect(page.getByText('Delivered to 0 of 0 devices')).toBeVisible();
	await page.keyboard.press('Escape');
	await expect(status).toBeFocused();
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

test('found a separate Direct group from a restored Worksite without losing Workers', async ({
	page,
	request,
	activeWorksite
}) => {
	await request.post('/api/workers', { data: [{ name: 'Local Organizer' }] });
	await request.post('/api/sync', { data: { action: 'enable', mode: 'direct_arti' } });
	await request.post('/api/sync/fixture?disconnected_after_restore');
	await page.goto('/settings#sync');
	await button(page, 'Review options').click();
	await page.getByRole('radio', { name: /Direct Sync/ }).check();
	await button(page, 'Start a new synced Worksite').click();
	await expect(page.getByText('This device', { exact: true })).toBeVisible();
	await expect
		.poll(() => page.evaluate(() => localStorage.getItem('wobble.active-worksite-id')))
		.not.toBe(activeWorksite.id);
	await page.getByRole('link', { name: 'Workers', exact: true }).first().click();
	await expect(page.getByRole('row', { name: /Local Organizer/ })).toBeVisible();
});
