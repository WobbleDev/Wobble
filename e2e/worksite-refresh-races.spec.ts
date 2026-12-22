/**
 * A refresh is still on its way when the user moves on. Each test holds that reply, or the
 * next page's code, until the two overlap in the order that used to go wrong.
 *
 * The browser contexts here are built by hand: the fixture's context pins every request to
 * one Worksite in a header, which would hide a switch the app failed to keep.
 */
import type { APIRequestContext, Browser, Page } from '@playwright/test';
import { activeWorksiteHeaderName, activeWorksiteStorageKey } from './api.ts';
import { expect, test, testId } from './fixtures.ts';

/** A promise and the call that settles it: what holds a request until the test lets it go. */
function gate() {
	let open!: () => void;
	const opened = new Promise<void>((resolve) => (open = resolve));
	return { open, opened };
}

async function makeWorksite(request: APIRequestContext, name: string) {
	const created = await request.post('/api/worksite');
	expect(created.status(), await created.text()).toBe(201);
	const { worksite } = (await created.json()) as { worksite: { id: string } };
	const headers = { [activeWorksiteHeaderName]: worksite.id };
	const named = await request.put('/api/worksite', { headers, data: { name } });
	expect(named.ok(), await named.text()).toBeTruthy();
	const added = await request.post('/api/workers', { headers, data: [{ name: 'Ada Example' }] });
	expect(added.ok(), await added.text()).toBeTruthy();
	return { id: worksite.id, name };
}

/** A page on the Workers table of this Worksite, in a context that only the app steers. */
async function openWorkers(browser: Browser, baseURL: string, id: string): Promise<Page> {
	const context = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
	await context.addInitScript(
		([key, value]) => {
			window.wobbleSkipSplash = true;
			// Seeded once: afterwards the stored id is whatever the app made it.
			if (!localStorage.getItem(key)) localStorage.setItem(key, value);
		},
		[activeWorksiteStorageKey, id] as const
	);
	const page = await context.newPage();
	await page.goto('/workers');
	await expect(page.getByRole('button', { name: 'Edit assessment for Ada Example' })).toBeVisible();
	return page;
}

async function makeLeader(page: Page) {
	await page.getByRole('button', { name: 'Edit assessment for Ada Example' }).click();
	await page.getByRole('menuitemradio', { name: 'Leader' }).click();
}

test('a late reply for the old Worksite cannot undo a switch', async ({
	browser,
	baseURL,
	request
}) => {
	const before = await makeWorksite(request, testId('Before'));
	const after = await makeWorksite(request, testId('After'));
	const page = await openWorkers(browser, baseURL!, before.id);

	const reply = gate();
	const landed = gate();
	let held = false;
	await page.route('**/api/dataset', async (route) => {
		if (held) return route.continue();
		const response = await route.fetch();
		held = true;
		await reply.opened;
		await route.fulfill({ response });
		landed.open();
	});
	// The switch reloads the app's data, starting with this read. Hold it until the old
	// Worksite's reply has arrived, after the switch was accepted.
	await page.route('**/api/boot-status', async (route) => {
		if (held) {
			reply.open();
			await landed.opened;
		}
		await route.continue();
	});

	await makeLeader(page);
	await expect.poll(() => held).toBe(true);
	await page.getByRole('button', { name: `Active Worksite: ${before.name}` }).click();
	await page.getByRole('menuitem', { name: after.name, exact: true }).click();
	await landed.opened;

	await expect(page).toHaveURL('/overview');
	await expect(page.getByRole('button', { name: /^Active Worksite: / })).toHaveAccessibleName(
		`Active Worksite: ${after.name}`
	);
	expect(await page.evaluate((key) => localStorage.getItem(key), activeWorksiteStorageKey)).toBe(
		after.id
	);
	await page.context().close();
});

test('a save that lands during a navigation reaches the next page', async ({
	browser,
	baseURL,
	request
}) => {
	const worksite = await makeWorksite(request, testId('Site'));
	const page = await openWorkers(browser, baseURL!, worksite.id);

	const reply = gate();
	const code = gate();
	let held = false;
	let holdCode = false;
	let codeHeld = 0;
	await page.route('**/api/dataset', async (route) => {
		if (held) return route.continue();
		const response = await route.fetch();
		held = true;
		await reply.opened;
		await route.fulfill({ response });
	});
	// Overview's code has not been fetched yet, so holding it keeps the navigation open.
	await page.route('**/_app/**/*.js', async (route) => {
		if (holdCode) {
			codeHeld += 1;
			await code.opened;
		}
		await route.continue();
	});

	await makeLeader(page);
	await expect.poll(() => held).toBe(true);
	holdCode = true;
	await page.getByRole('link', { name: 'Overview', exact: true }).click();
	await expect.poll(() => codeHeld).toBeGreaterThan(0);

	const arrived = page.waitForResponse('**/api/dataset');
	reply.open();
	await (await arrived).finished();
	// Nothing on screen marks the refresh finishing under a navigation, so give it a moment.
	await page.waitForTimeout(300);
	holdCode = false;
	code.open();

	await expect(page).toHaveURL('/overview');
	// The only Worker is now a Leader, so support is everyone.
	await expect(page.locator('[data-support-figure]')).toHaveText('100%');
	await page.context().close();
});

test('a switch chosen while a refresh is being shown takes effect', async ({
	browser,
	baseURL,
	request
}) => {
	const before = await makeWorksite(request, testId('Before'));
	const after = await makeWorksite(request, testId('After'));
	const page = await openWorkers(browser, baseURL!, before.id);

	// Showing a refresh and showing a switch each start by asking for the boot status. Hold
	// the first until the switch has asked too, then answer them in the order they were sent.
	const switchAsked = gate();
	const firstAnswered = gate();
	let asked = 0;
	await page.route('**/api/boot-status', async (route) => {
		asked += 1;
		if (asked === 1) {
			await switchAsked.opened;
			await route.fulfill({ response: await route.fetch() });
			firstAnswered.open();
			return;
		}
		switchAsked.open();
		await firstAnswered.opened;
		await route.continue();
	});

	await makeLeader(page);
	await expect.poll(() => asked).toBe(1);
	await page.getByRole('button', { name: `Active Worksite: ${before.name}` }).click();
	await page.getByRole('menuitem', { name: after.name, exact: true }).click();
	await firstAnswered.opened;

	await expect(page).toHaveURL('/overview');
	await expect(page.getByRole('button', { name: /^Active Worksite: / })).toHaveAccessibleName(
		`Active Worksite: ${after.name}`
	);
	expect(await page.evaluate((key) => localStorage.getItem(key), activeWorksiteStorageKey)).toBe(
		after.id
	);
	await page.context().close();
});
