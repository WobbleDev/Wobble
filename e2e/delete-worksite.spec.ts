import type { BrowserContext, Locator, Page } from '@playwright/test';
import { appReady } from './page-ready.ts';
import { expect, test, testId } from './fixtures.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { activeWorksiteHeaderName } from './api.ts';

const deleteWorksiteButton = 'Delete Worksite';

type TestWorksite = { id: string; name: string };

/**
 * DELETE /api/worksite acts on the Active Worksite and re-selects the earliest survivor, so
 * repeated deletes drain the database. A null `worksite` (or a 409) means the list is empty.
 *
 * The header is cleared first: a write whose `x-wobble-worksite` header names a Worksite that
 * a previous delete removed is refused with a 409 instead of retargeted, so a header that goes
 * stale on the first delete would stop the drain after one Worksite.
 */
async function removeEveryWorksite(context: BrowserContext): Promise<void> {
	await context.setExtraHTTPHeaders({});
	for (let guard = 0; guard < 50; guard += 1) {
		const response = await context.request.delete('/api/worksite');
		if (response.status() === 409) return;
		expect(response.status()).toBe(200);
		if (((await response.json()) as { worksite: unknown }).worksite === null) return;
	}

	throw new Error('Worksites did not drain.');
}

async function createWorksite(context: BrowserContext): Promise<TestWorksite> {
	const created = await context.request.post('/api/worksite');
	expect(created.status()).toBe(201);

	return ((await created.json()) as { worksite: TestWorksite }).worksite;
}

async function nameWorksite(
	context: BrowserContext,
	worksite: TestWorksite,
	name: string
): Promise<TestWorksite> {
	const named = await context.request.put('/api/worksite', {
		headers: { [activeWorksiteHeaderName]: worksite.id },
		data: { name }
	});
	expect(named.ok()).toBeTruthy();

	return { id: worksite.id, name };
}

/** Selects the Worksite on the server, then makes every later request name it. */
async function activateWorksite(context: BrowserContext, id: string): Promise<void> {
	const selection = await context.request.put('/api/worksite/active', { data: { id } });
	expect(selection.ok()).toBeTruthy();
	await context.setExtraHTTPHeaders({ [activeWorksiteHeaderName]: id });
}

/** Leaves exactly one Worksite, selected in the browser context, and returns it. */
async function createSoleWorksite(context: BrowserContext): Promise<TestWorksite> {
	await removeEveryWorksite(context);
	const worksite = await createWorksite(context);
	await activateWorksite(context, worksite.id);

	return worksite;
}

/** Seeds a Worker with a Note through the supported operations, not raw database writes. */
async function seedWorkerWithNote(context: BrowserContext, name: string): Promise<void> {
	const attributes = await context.request.put('/api/attributes', { data: wireDefinitions([]) });
	expect(attributes.ok()).toBeTruthy();

	const created = await context.request.post('/api/workers', {
		data: {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({}),
			agitations: [],
			languages: [],
			relationships: [],
			notes: [
				{
					id: `${name}-note`,
					text: 'Kept until the Worksite is deleted.',
					timestamp: new Date().toISOString()
				}
			]
		}
	});
	expect(created.status()).toBe(201);
}

async function openConfirmation(page: Page, worksite: TestWorksite): Promise<Locator> {
	await page.goto('/configuration');
	await appReady(page);
	await expect(page.getByRole('region', { name: 'Danger zone' })).toBeVisible();
	await page.getByRole('button', { name: deleteWorksiteButton }).click();

	const dialog = page.getByRole('alertdialog');
	await expect(dialog.getByRole('heading', { name: `Delete ${worksite.name}?` })).toBeVisible();

	return dialog;
}

/** Leaves an unsaved Worksite name in the Configuration draft. */
async function typeWorksiteName(page: Page, name: string): Promise<void> {
	await page.getByRole('button', { name: 'Edit worksite name' }).click();
	const input = page.getByRole('textbox', { name: 'Worksite name' });
	await input.fill(name);
	await input.press('Enter');
}

/** Fills the typed confirmation the dialog asks for when the Worksite has Workers. */
async function typeConfirmation(dialog: Locator, worksite: TestWorksite): Promise<void> {
	await dialog
		.getByRole('textbox', { name: `Type ${worksite.name} to confirm` })
		.fill(worksite.name);
}

test.describe('Worksite deletion', () => {
	// The database is shared across a run, so these destructive cases must not race.
	test.describe.configure({ mode: 'serial' });

	test('exposes accessible names and descriptions for the zone, action, and confirmation', async ({
		page,
		activeWorksite
	}) => {
		await page.goto('/configuration');
		await appReady(page);

		const zone = page.getByRole('region', { name: 'Danger zone' });
		await expect(zone).toBeVisible();
		await expect(zone).toHaveAccessibleDescription(/permanently removes/);

		const deleteAction = zone.getByRole('button', { name: deleteWorksiteButton });
		await expect(deleteAction).toHaveAccessibleDescription(/permanently removes/);

		await deleteAction.click();
		const dialog = page.getByRole('alertdialog');
		await expect(dialog).toHaveAccessibleName(`Delete ${activeWorksite.name}?`);
		await expect(dialog).toHaveAccessibleDescription(/cannot be undone/);
		await expect(dialog).not.toContainText('Unsaved Configuration changes');
	});

	test('warns that unsaved Configuration changes are discarded with the Worksite', async ({
		page,
		activeWorksite
	}) => {
		await page.goto('/configuration');
		await appReady(page);
		await page.getByRole('button', { name: 'Add an agitation' }).click();
		await page.getByLabel('Add an agitation').fill('Unsaved agitation');

		await page.getByRole('button', { name: deleteWorksiteButton }).click();
		const dialog = page.getByRole('alertdialog');
		await expect(
			dialog.getByRole('heading', { name: `Delete ${activeWorksite.name}?` })
		).toBeVisible();
		await expect(dialog).toContainText(
			'Unsaved Configuration changes are discarded with this worksite.'
		);
	});

	test('cancelling the confirmation changes nothing', async ({ page, context, activeWorksite }) => {
		await seedWorkerWithNote(context, 'Kept Worker');

		const dialog = await openConfirmation(page, activeWorksite);
		await dialog.getByRole('button', { name: 'Cancel' }).click();
		await expect(dialog).toBeHidden();

		await expect(page).toHaveURL(/\/configuration$/);
		const current = await context.request.get('/api/worksite');
		expect(((await current.json()) as { worksite: TestWorksite }).worksite.id).toBe(
			activeWorksite.id
		);
		await page.goto('/workers');
		// The Name cell holds the desktop span and the below-lg "Show details" button,
		// so the row is the one element that names the Worker exactly once.
		await expect(page.getByRole('row', { name: /Kept Worker/ })).toBeVisible();
	});

	test('arms deletion only for the exact Worksite name or delete', async ({ page, context }) => {
		const worksite = await createSoleWorksite(context);
		await seedWorkerWithNote(context, 'Guarded Worker');

		const dialog = await openConfirmation(page, worksite);
		const deleteAction = dialog.getByRole('button', { name: deleteWorksiteButton });
		const confirmation = dialog.getByRole('textbox', {
			name: `Type ${worksite.name} to confirm`
		});

		await expect(confirmation).toBeVisible();
		await expect(deleteAction).toBeDisabled();

		await confirmation.fill('Not the Worksite');
		await expect(deleteAction).toBeDisabled();

		await confirmation.fill('delete');
		await expect(deleteAction).toBeEnabled();

		// Cancelling forgets what was typed, so reopening starts unarmed again.
		await dialog.getByRole('button', { name: 'Cancel' }).click();
		await expect(dialog).toBeHidden();
		await page.getByRole('button', { name: deleteWorksiteButton }).click();
		await expect(confirmation).toHaveValue('');
		await expect(deleteAction).toBeDisabled();

		await typeConfirmation(dialog, worksite);
		await expect(deleteAction).toBeEnabled();
		await deleteAction.click();

		await expect(page).toHaveURL(/\/overview$/);
	});

	test('allows deleting an empty Worksite without typed confirmation', async ({
		page,
		context
	}) => {
		const worksite = await createSoleWorksite(context);

		const dialog = await openConfirmation(page, worksite);
		await expect(dialog.getByRole('textbox')).toHaveCount(0);
		const deleteAction = dialog.getByRole('button', { name: deleteWorksiteButton });
		await expect(deleteAction).toBeEnabled();

		await deleteAction.click();
		await expect(page).toHaveURL(/\/overview$/);
	});

	test('names the Worker count and destruction scope, then lands on the survivor', async ({
		page,
		context
	}) => {
		await removeEveryWorksite(context);
		const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
		const survivor = await nameWorksite(context, await createWorksite(context), testId('Survivor'));
		await activateWorksite(context, doomed.id);
		await seedWorkerWithNote(context, 'Doomed Worker');

		const dialog = await openConfirmation(page, doomed);
		await expect(dialog).toContainText('1 worker');
		await expect(dialog).toContainText('Notes');
		await expect(dialog).toContainText('Relationships');
		await expect(dialog).toContainText('Attributes');
		await expect(dialog).toContainText('Agitations');
		await expect(dialog).toContainText('Languages');
		await expect(dialog).toContainText('Saved views');
		await expect(dialog).toContainText('cannot be undone');

		await typeConfirmation(dialog, doomed);
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();

		await expect(page).toHaveURL(/\/overview$/);
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${survivor.name}` })
		).toBeVisible();

		await page.getByRole('button', { name: `Active Worksite: ${survivor.name}` }).click();
		await expect(page.getByRole('menuitem', { name: doomed.name, exact: true })).toHaveCount(0);
		await page.keyboard.press('Escape');

		// Nothing of the deleted Worksite is left, here or on a page reached without a reload.
		await expect(page.getByText(doomed.name)).toHaveCount(0);
		await page.getByRole('link', { name: 'Workers', exact: true }).click();
		await expect(page).toHaveURL(/\/workers$/);
		await expect(page.getByRole('heading', { name: 'Workers', level: 1 })).toBeVisible();
		await expect(page.getByText('Doomed Worker')).toHaveCount(0);
		await expect(page.getByText(doomed.name)).toHaveCount(0);
	});

	test('a failed read right after a delete does not leave the deleted Worksite on screen', async ({
		page,
		context
	}) => {
		await removeEveryWorksite(context);
		const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
		const survivor = await nameWorksite(context, await createWorksite(context), testId('Survivor'));
		await activateWorksite(context, doomed.id);
		const dialog = await openConfirmation(page, doomed);

		let reads = 0;
		await page.route('**/api/dataset', (route) =>
			reads++ === 0 ? route.fulfill({ status: 500, body: '{}' }) : route.fallback()
		);
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();

		await expect(page).toHaveURL(/\/overview$/);
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${survivor.name}` })
		).toBeVisible();
		await expect(page.getByText(doomed.name)).toHaveCount(0);
		// The failed one, then the fresh start's.
		expect(reads).toBeGreaterThan(1);
	});

	for (const { when, failFirstRead } of [
		{ when: 'the read after it works', failFirstRead: false },
		{ when: 'the read after it fails', failFirstRead: true }
	]) {
		test(`deleting with unsaved changes asks nothing more and drops them when ${when}`, async ({
			page,
			context
		}) => {
			await removeEveryWorksite(context);
			const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
			const survivor = await nameWorksite(
				context,
				await createWorksite(context),
				testId('Survivor')
			);
			await activateWorksite(context, doomed.id);
			const dialog = await openConfirmation(page, doomed);
			await dialog.getByRole('button', { name: 'Cancel' }).click();
			await typeWorksiteName(page, 'Draft of the deleted one');
			const prompts: string[] = [];
			page.on('dialog', (prompt) => {
				prompts.push(prompt.type());
				void prompt.dismiss();
			});
			if (failFirstRead) {
				let reads = 0;
				await page.route('**/api/dataset', (route) =>
					reads++ === 0 ? route.fulfill({ status: 500, body: '{}' }) : route.fallback()
				);
			}

			await page.getByRole('button', { name: deleteWorksiteButton }).click();
			await page
				.getByRole('alertdialog')
				.getByRole('button', { name: deleteWorksiteButton })
				.click();

			await expect(page).toHaveURL(/\/overview$/);
			await expect(
				page.getByRole('button', { name: `Active Worksite: ${survivor.name}` })
			).toBeVisible();
			await expect(page.getByRole('alertdialog')).toHaveCount(0);
			expect(prompts).toEqual([]);
		});
	}

	test('a draft typed while the read after a delete is slow raises no prompt and is dropped', async ({
		page,
		context
	}) => {
		await removeEveryWorksite(context);
		const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
		const survivor = await nameWorksite(context, await createWorksite(context), testId('Survivor'));
		await activateWorksite(context, doomed.id);
		const dialog = await openConfirmation(page, doomed);
		let release: () => void = () => {};
		const gate = new Promise<void>((resolve) => (release = resolve));
		let reads = 0;
		await page.route('**/api/dataset', async (route) => {
			if (reads++ === 0) await gate;
			await route.fallback();
		});

		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();
		await expect.poll(() => reads).toBe(1);
		await typeWorksiteName(page, 'Typed after the delete');
		release();

		const discard = page.getByRole('alertdialog', { name: 'Discard unsaved changes?' });
		const overview = page.getByRole('heading', { name: 'Overview', level: 1 });
		await expect(overview.or(discard)).toBeVisible();
		expect(await discard.isVisible()).toBe(false);
		await expect(page).toHaveURL(/\/overview$/);
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${survivor.name}` })
		).toBeVisible();
		await expect(page.getByText('Typed after the delete')).toHaveCount(0);
	});

	test('failed read after typing asks nothing natively', async ({ page, context }) => {
		await removeEveryWorksite(context);
		const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
		const survivor = await nameWorksite(context, await createWorksite(context), testId('Survivor'));
		await activateWorksite(context, doomed.id);
		const dialog = await openConfirmation(page, doomed);
		const prompts: string[] = [];
		page.on('dialog', (prompt) => {
			prompts.push(prompt.type());
			void prompt.accept();
		});
		let release: () => void = () => {};
		const gate = new Promise<void>((resolve) => (release = resolve));
		let reads = 0;
		await page.route('**/api/dataset', async (route) => {
			if (reads++ === 0) {
				await gate;
				await route.fulfill({ status: 500, body: '{}' });
			} else await route.fallback();
		});
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();
		await expect.poll(() => reads).toBe(1);
		await typeWorksiteName(page, 'Typed after the delete');
		release();
		await expect(page).toHaveURL(/\/overview$/);
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${survivor.name}` })
		).toBeVisible();
		expect(prompts).toEqual([]);
	});

	test('the next Worksite and a failed delete still guard a draft', async ({ page, context }) => {
		await removeEveryWorksite(context);
		const doomed = await nameWorksite(context, await createWorksite(context), testId('Doomed'));
		const survivor = await nameWorksite(context, await createWorksite(context), testId('Survivor'));
		await activateWorksite(context, doomed.id);
		const discard = page.getByRole('alertdialog', { name: 'Discard unsaved changes?' });
		const workers = page.getByRole('link', { name: 'Workers', exact: true }).first();
		// 1. a refused delete: the Worksite still exists
		let refuse = true;
		await page.route('**/api/worksite', (route) =>
			refuse && route.request().method() === 'DELETE'
				? route.fulfill({ status: 500, contentType: 'application/json', body: '{"error":"no"}' })
				: route.fallback()
		);
		let dialog = await openConfirmation(page, doomed);
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();
		await expect(dialog.getByRole('alert')).toBeVisible();
		await dialog.getByRole('button', { name: 'Cancel' }).click();
		await typeWorksiteName(page, 'Real draft one');
		await workers.click();
		await expect(discard).toBeVisible();
		await discard.getByRole('button').first().click();
		await expect(page).toHaveURL(/\/configuration$/);
		// 2. delete it with that draft open, then draft in the survivor
		refuse = false;
		await page.getByRole('button', { name: deleteWorksiteButton }).click();
		dialog = page.getByRole('alertdialog');
		await expect(dialog.getByText(/unsaved/i)).toBeVisible();
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();
		await expect(page).toHaveURL(/\/overview$/);
		await context.setExtraHTTPHeaders({});
		await page.getByRole('link', { name: 'Configuration', exact: true }).first().click();
		await expect(page.getByRole('button', { name: 'Edit worksite name' })).toBeVisible();
		await expect(page.getByText(survivor.name).first()).toBeVisible();
		await typeWorksiteName(page, 'Real draft two');
		await workers.click();
		await expect(discard).toBeVisible();
	});

	test('warns it is the only Worksite and returns to the create-a-worksite state', async ({
		page,
		context
	}) => {
		const worksite = await createSoleWorksite(context);

		const dialog = await openConfirmation(page, worksite);
		await expect(dialog.getByText(/This is your only worksite/)).toBeVisible();

		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();

		await expect(page).toHaveURL(/\/overview$/);
		const emptyShell = page.getByRole('heading', { name: 'Create a Worksite' });
		await expect(emptyShell).toBeVisible();

		// A Worksite-requiring page must not strand the user.
		await page.goto('/configuration');
		await expect(page).toHaveURL(/\/overview$/);
		await expect(emptyShell).toBeVisible();

		// From the empty shell the user can create and activate a new Worksite.
		await appReady(page);
		await page.getByRole('button', { name: 'New Worksite' }).click();
		await expect(page).toHaveURL(/\/overview\?setup=1$/);
		await page
			.getByRole('dialog', { name: 'Set up your worksite' })
			.getByRole('button', { name: 'Skip setup' })
			.click();
		await expect(page).toHaveURL(/\/overview$/);
		await expect(page.getByRole('button', { name: /^Active Worksite: / })).toBeVisible();
	});

	test('shows progress and disables both actions while the deletion is in flight', async ({
		page,
		context
	}) => {
		const worksite = await createSoleWorksite(context);
		const dialog = await openConfirmation(page, worksite);

		let releaseDelete: () => void = () => {};
		const deleteGate = new Promise<void>((resolve) => {
			releaseDelete = resolve;
		});
		await page.route('**/api/worksite', async (route) => {
			if (route.request().method() !== 'DELETE') {
				await route.continue();
				return;
			}

			await deleteGate;
			await route.continue();
		});

		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();

		await expect(dialog.getByRole('button', { name: 'Deleting…' })).toBeDisabled();
		await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeDisabled();

		// Dismissal stays blocked while the deletion is in flight.
		await page.keyboard.press('Escape');
		await expect(dialog).toBeVisible();

		releaseDelete();
		await expect(page).toHaveURL(/\/overview$/);
	});

	test('a failed deletion keeps the dialog open, reports inline, and leaves the data intact', async ({
		page,
		context
	}) => {
		const worksite = await createSoleWorksite(context);
		await seedWorkerWithNote(context, 'Intact Worker');

		await page.route('**/api/worksite', async (route) => {
			if (route.request().method() !== 'DELETE') {
				await route.continue();
				return;
			}

			await route.fulfill({
				status: 500,
				contentType: 'application/json',
				body: JSON.stringify({ message: 'Could not delete the worksite.' })
			});
		});

		const dialog = await openConfirmation(page, worksite);
		await typeConfirmation(dialog, worksite);
		await dialog.getByRole('button', { name: deleteWorksiteButton }).click();

		await expect(dialog).toBeVisible();
		await expect(dialog.getByRole('alert')).toHaveText('Could not delete the worksite.');
		await expect(page).toHaveURL(/\/configuration$/);
		await expect(dialog.getByRole('button', { name: deleteWorksiteButton })).toBeEnabled();
		await expect(dialog.getByRole('button', { name: 'Cancel' })).toBeEnabled();

		// The Worksite and all of its records survive the failed request.
		await page.reload();
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${worksite.name}` })
		).toBeVisible();
		await page.goto('/workers');
		await expect(page.getByRole('row', { name: /Intact Worker/ })).toBeVisible();
	});
});

test('empty Worksite switcher can still join a synced Worksite when 0 Worksites exist', async ({
	page,
	context
}) => {
	await createSoleWorksite(context);
	expect(
		(
			await context.request.post('/api/sync', {
				data: { action: 'enable', mode: 'direct_arti' }
			})
		).ok()
	).toBe(true);
	const invited = await context.request.post('/api/sync', {
		data: { action: 'invite', target: '' }
	});
	expect(invited.ok()).toBe(true);
	const { ticket } = (await invited.json()) as { ticket: string };

	await removeEveryWorksite(context);
	await page.goto('/overview');
	await appReady(page);
	await page.getByRole('button', { name: 'Select a worksite' }).click();
	await page.getByRole('menuitem', { name: 'Join a synced Worksite…' }).click();
	const joinDialog = page.getByRole('dialog', { name: 'Join a synced Worksite' });
	await joinDialog.getByLabel('Paste invitation code').fill(ticket);
	await joinDialog.getByRole('button', { name: 'Request access', exact: true }).click();
	await expect(joinDialog.getByText('Request sent', { exact: true })).toBeVisible();
	await joinDialog.getByRole('button', { name: 'Check approval', exact: true }).click();
	await expect(joinDialog.getByText('Worksite opened', { exact: true })).toBeVisible();
	await joinDialog.getByRole('button', { name: 'Done', exact: true }).click();
	await expect(joinDialog).toBeHidden();
	await expect(page.getByRole('button', { name: /^Active Worksite: / })).toBeVisible();
});
