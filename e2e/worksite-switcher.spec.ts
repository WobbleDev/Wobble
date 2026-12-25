import type { APIRequestContext, Browser } from '@playwright/test';
import {
	activeWorksiteHeaderName,
	activeWorksiteStorageKey,
	readStoredActiveWorksiteId
} from './api.ts';
import { expect, test, testId } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { call, isCall, onCall } from './calls.ts';

test('the navigation rail creates and switches Worksites without carrying prior URL state', async ({
	page,
	activeWorksite
}) => {
	await page.goto('/workers?worksiteState=previous');
	await appReady(page);
	await expect(page.getByRole('link', { name: 'Configuration' })).toBeVisible();

	const createFirst = page.waitForResponse((response) =>
		isCall(response.request(), 'createWorksite')
	);
	await page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();

	await expect(page).toHaveURL(/\/overview\?setup=1$/);
	const firstWorksiteResponse = await createFirst;
	const firstWorksite = (await firstWorksiteResponse.json()).value;
	await expect(
		page.getByRole('button', { name: `Active Worksite: ${firstWorksite.name}` })
	).toBeVisible();
	await page
		.getByRole('dialog', { name: 'Set up your worksite' })
		.getByRole('button', { name: 'Skip setup' })
		.click();

	const createSecond = page.waitForResponse((response) =>
		isCall(response.request(), 'createWorksite')
	);
	await page.getByRole('button', { name: `Active Worksite: ${firstWorksite.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();

	await expect(page).toHaveURL(/\/overview\?setup=1$/);
	const secondWorksiteResponse = await createSecond;
	const secondWorksite = (await secondWorksiteResponse.json()).value;
	await expect(
		page.getByRole('button', { name: `Active Worksite: ${secondWorksite.name}` })
	).toBeVisible();

	await page.getByRole('button', { name: `Active Worksite: ${secondWorksite.name}` }).click();
	await expect(
		page.getByRole('menuitem', { name: activeWorksite.name, exact: true })
	).toBeVisible();
	await expect(page.getByRole('menuitem', { name: firstWorksite.name, exact: true })).toBeVisible();
	await expect(
		page.getByRole('menuitem', { name: secondWorksite.name, exact: true })
	).toBeVisible();
	await page.goto('/workers?worksiteState=previous');
	await appReady(page);
	await page.getByRole('button', { name: `Active Worksite: ${secondWorksite.name}` }).click();
	await page.getByRole('menuitem', { name: activeWorksite.name, exact: true }).click();

	await expect(page).toHaveURL(/\/overview$/);
	await expect(
		page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` })
	).toBeVisible();

	await page.reload();
	await appReady(page);
	await expect(page).toHaveURL(/\/overview$/);
	await expect(
		page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` })
	).toBeVisible();
});

/**
 * Two named Worksites, the first with a Worker, and a page on its Workers table. The context
 * is built by hand: the fixture's pins every request to one Worksite in a header, which would
 * hide where the app's own requests go.
 */
async function openFirstOfTwo(browser: Browser, baseURL: string, request: APIRequestContext) {
	const make = async (name: string) => {
		const created = await call(request, 'createWorksite');
		expect(created.ok(), await created.text()).toBeTruthy();
		const { worksite } = (await created.json()) as { worksite: { id: string } };
		const headers = { [activeWorksiteHeaderName]: worksite.id };
		expect((await call(request, 'changeWorksite', { name }, { headers })).ok()).toBe(true);
		return { id: worksite.id, name, headers };
	};
	const previous = await make(testId('Previous'));
	const other = await make(testId('Other'));
	const worker = testId('Worker');
	const added = await call(request, 'importWorkers', [{ name: worker }], {
		headers: previous.headers
	});
	expect(added.ok()).toBe(true);

	const context = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
	await context.addInitScript(
		([key, value]) => {
			window.wobbleSkipSplash = true;
			// Seeded once: afterwards the stored id is whatever the app made it.
			if (!localStorage.getItem(key)) localStorage.setItem(key, value);
		},
		[activeWorksiteStorageKey, previous.id] as const
	);
	const page = await context.newPage();
	await page.goto('/workers');
	await appReady(page);
	await expect(page.getByRole('row', { name: new RegExp(worker) })).toBeVisible();
	return { context, page, previous, other, worker };
}

test('a switch leaves nothing of the previous Worksite on the page', async ({
	browser,
	baseURL,
	request
}) => {
	const { context, page, previous, other, worker } = await openFirstOfTwo(
		browser,
		baseURL!,
		request
	);

	await page.getByRole('button', { name: `Active Worksite: ${previous.name}` }).click();
	await page.getByRole('menuitem', { name: other.name, exact: true }).click();

	await expect(page).toHaveURL(/\/overview$/);
	await expect(page.getByRole('button', { name: `Active Worksite: ${other.name}` })).toBeVisible();
	await expect(page.getByText(previous.name)).toHaveCount(0);
	await expect(page.getByText(worker)).toHaveCount(0);
	await page.getByRole('link', { name: 'Workers', exact: true }).click();
	await expect(page).toHaveURL(/\/workers$/);
	await expect(page.getByRole('heading', { name: 'Workers', level: 1 })).toBeVisible();
	await expect(page.getByText(worker)).toHaveCount(0);
	await expect(page.getByText(previous.name)).toHaveCount(0);
	await context.close();
});

test('a new Worksite that cannot be read is not switched to', async ({
	browser,
	baseURL,
	request
}) => {
	const { context, page, previous } = await openFirstOfTwo(browser, baseURL!, request);
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { code: 'unexpected', message: 'Read failed.' } })
	);

	await page.getByRole('button', { name: `Active Worksite: ${previous.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();

	await expect(page.getByRole('alert')).toHaveText('Could not switch the worksite.');
	await expect(page).toHaveURL(/\/workers$/);
	await expect(
		page.getByRole('button', { name: `Active Worksite: ${previous.name}` })
	).toBeVisible();
	// Edits to the Worksite still on screen must keep going to it.
	expect(await readStoredActiveWorksiteId(page)).toBe(previous.id);
	await context.close();
});

test('edits made while a new Worksite is being read go to the one still on screen', async ({
	browser,
	baseURL,
	request
}) => {
	const { context, page, previous, worker } = await openFirstOfTwo(browser, baseURL!, request);
	let release: () => void = () => {};
	const gate = new Promise<void>((resolve) => (release = resolve));
	let reads = 0;
	await onCall(page, 'loadDataset', async (route) => {
		if (reads++ === 0) await gate;
		await route.continue();
	});

	await page.getByRole('button', { name: `Active Worksite: ${previous.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();
	await expect.poll(() => reads).toBe(1);

	const edit = page.waitForRequest((sent) => isCall(sent, 'editWorker'));
	await page.getByRole('button', { name: `Edit assessment for ${worker}` }).click();
	await page.getByRole('menuitemradio', { name: 'Leader' }).click();
	const sent = await edit;
	expect(JSON.parse(sent.postData() ?? '{}').worksite).toBe(previous.id);
	expect((await sent.response())?.ok()).toBe(true);

	release();
	await expect(page).toHaveURL(/\/overview\?setup=1$/);
	expect(await readStoredActiveWorksiteId(page)).not.toBe(previous.id);
	await context.close();
});

test('a new Worksite that gets shown stays remembered when a later read fails', async ({
	browser,
	baseURL,
	request
}) => {
	const { context, page, previous, worker } = await openFirstOfTwo(browser, baseURL!, request);
	let release: () => void = () => {};
	const gate = new Promise<void>((resolve) => (release = resolve));
	let reads = 0;
	await onCall(page, 'loadDataset', async (route) => {
		reads += 1;
		if (reads === 1) {
			const response = await route.fetch();
			await gate;
			return route.fulfill({ response });
		}
		if (reads === 2) return route.continue();
		return route.fulfill({ json: { code: 'unexpected', message: 'Read failed.' } });
	});
	// Lets the save's held reply land before the switch is accepted.
	await onCall(page, 'chooseWorksite', async (route) => {
		release();
		await new Promise((done) => setTimeout(done, 500));
		await route.continue();
	});

	await page.getByRole('button', { name: `Edit assessment for ${worker}` }).click();
	await page.getByRole('menuitemradio', { name: 'Leader' }).click();
	await expect.poll(() => reads).toBe(1);
	const created = page.waitForResponse((response) => isCall(response.request(), 'createWorksite'));
	await page.getByRole('button', { name: `Active Worksite: ${previous.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();
	const { value: worksite } = (await (await created).json()) as {
		value: { id: string; name: string };
	};

	await expect(
		page.getByRole('button', { name: `Active Worksite: ${worksite.name}` })
	).toBeVisible();
	await expect(page.getByRole('button', { name: /^Active Worksite: / })).toBeEnabled();
	expect(await readStoredActiveWorksiteId(page)).toBe(worksite.id);
	await context.close();
});

test('the Settings breadcrumb omits the Worksite while other routes keep it', async ({
	page,
	activeWorksite
}) => {
	await page.goto('/settings');
	await appReady(page);

	const breadcrumbs = page.getByRole('navigation', { name: 'breadcrumb' });
	const items = breadcrumbs.locator('[data-slot="breadcrumb-item"]');
	await expect(items).toHaveCount(1);
	await expect(breadcrumbs.getByText('Settings', { exact: true })).toBeVisible();
	await expect(breadcrumbs.locator('[data-slot="breadcrumb-link"]')).toHaveCount(0);
	await expect(breadcrumbs.locator('[data-slot="breadcrumb-separator"]')).toHaveCount(0);
	await expect(breadcrumbs.getByText(activeWorksite.name, { exact: true })).toHaveCount(0);

	await page.goto('/workers');
	await appReady(page);
	await expect(items).toHaveCount(2);
	await expect(
		breadcrumbs.getByRole('link', { name: activeWorksite.name, exact: true })
	).toBeVisible();
	await expect(breadcrumbs.getByText('Workers', { exact: true })).toBeVisible();
});

/*
 * The same dialog, reached through the switcher instead of the empty shell, and the
 * other way out of it: "Finish setup" saves the name, closes the dialog and drops
 * `?setup=1`, where the "Skip setup" above only closes the dialog. Both name variants run
 * because an empty name skips the PUT, which isolates the dismissal from the save.
 */
for (const variant of [
	{ label: 'a typed name', typed: 'Switched Worksite' },
	{ label: 'an empty name', typed: '' }
] as const) {
	test(`Finish setup with ${variant.label} dismisses the setup dialog from the switcher`, async ({
		page,
		activeWorksite
	}) => {
		await page.goto('/workers');
		await appReady(page);
		await expect(page.getByRole('link', { name: 'Configuration' })).toBeVisible();

		const created = page.waitForResponse((response) =>
			isCall(response.request(), 'createWorksite')
		);
		await page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` }).click();
		await page.getByRole('menuitem', { name: 'New Worksite' }).click();

		await expect(page).toHaveURL(/\/overview\?setup=1$/);
		const { value: worksite } = (await (await created).json()) as {
			value: { id: string; name: string };
		};

		const puts: unknown[] = [];
		page.on('request', (sent) => {
			if (isCall(sent, 'changeWorksite')) {
				puts.push(sent.postDataJSON().input);
			}
		});

		const setupDialog = page.getByRole('dialog', { name: 'Set up your worksite' });
		await expect(setupDialog).toBeVisible();
		await expect(setupDialog.getByLabel('Worksite name')).toHaveValue(worksite.name);

		await setupDialog.getByLabel('Worksite name').fill(variant.typed);
		await setupDialog.getByRole('button', { name: 'Finish setup' }).click();

		await expect(page.getByRole('dialog')).toHaveCount(0);
		await expect(page.locator('[data-slot="dialog-overlay"]')).toHaveCount(0);
		await expect(page).toHaveURL(/\/overview$/);
		expect(new URL(page.url()).searchParams.has('setup')).toBe(false);

		console.log(`Finish setup with ${variant.label} sent PUT bodies:`, JSON.stringify(puts));
		expect(puts).toEqual(variant.typed ? [{ name: variant.typed }] : []);

		// Setup stays closed, and the new name is the Active Worksite's once the page has
		// read it back — nothing invalidates after the PUT, so the rail keeps its old
		// label until the next load.
		const expectedName = variant.typed || worksite.name;
		await page.reload();
		await appReady(page);
		await expect(page.getByRole('dialog')).toHaveCount(0);
		expect(new URL(page.url()).searchParams.has('setup')).toBe(false);
		await expect(
			page.getByRole('button', { name: `Active Worksite: ${expectedName}` })
		).toBeVisible();
	});
}

test('deleting an open Worksite that is already gone deletes no other', async ({
	browser,
	baseURL,
	request
}) => {
	const { context, page, previous, other } = await openFirstOfTwo(browser, baseURL!, request);
	await page.getByRole('link', { name: 'Configuration' }).click();
	await page.getByRole('button', { name: 'Delete Worksite' }).click();
	const dialog = page.getByRole('alertdialog');
	await dialog.getByRole('textbox').fill(previous.name);
	const gone = await call(request, 'deleteWorksite', undefined, { headers: previous.headers });
	expect(gone.ok(), await gone.text()).toBeTruthy();

	await dialog.getByRole('button', { name: 'Delete Worksite' }).click();
	await expect(dialog.getByRole('alert')).toHaveText('There is no Active Worksite.');

	// The next load opens a Worksite that is left, and the page remembers that one.
	await page.reload();
	await appReady(page);
	await expect(page.getByRole('button', { name: /^Active Worksite: / })).toBeVisible();
	await expect(page.getByText(previous.name)).toHaveCount(0);
	expect(await readStoredActiveWorksiteId(page)).not.toBe(previous.id);
	await page.getByRole('button', { name: /^Active Worksite: / }).click();
	await expect(page.getByRole('menuitem', { name: other.name, exact: true })).toBeVisible();
	await context.close();
});

test.describe('in Spanish', () => {
	test.use({ locale: 'es-MX' });

	test('a new Worksite gets its first name and Attributes in the language on screen', async ({
		page,
		request
	}) => {
		await page.goto('/overview');
		await appReady(page);
		const created = page.waitForResponse((response) =>
			isCall(response.request(), 'createWorksite')
		);
		await page.getByRole('button', { name: /^Lugar de trabajo activo: / }).click();
		await page.getByRole('menuitem', { name: 'Nuevo lugar de trabajo' }).click();

		const { value: worksite } = (await (await created).json()) as {
			value: { id: string; name: string };
		};
		expect(worksite.name).toMatch(/^Mi lugar de trabajo( \d+)?$/);
		const dataset = await call(request, 'loadDataset', undefined, {
			headers: { [activeWorksiteHeaderName]: worksite.id }
		});
		const { attributes } = (await dataset.json()) as { attributes: { name: string }[] };
		expect(attributes.map(({ name }) => name)).toEqual(['Departamento', 'Puesto', 'Turnos']);
	});
});
