/**
 * Three moments an Assessment edit has to survive: a co-organizer's change arriving while the
 * save is on its way, a filter that no longer matches the edited Worker, and a look at every
 * screen that shows the value afterwards.
 */
import type { APIRequestContext, Browser, Page } from '@playwright/test';
import { activeWorksiteHeaderName, activeWorksiteStorageKey } from './api.ts';
import { expect, test, testId } from './fixtures.ts';

async function makeWorksite(request: APIRequestContext) {
	const created = await request.post('/api/worksite');
	expect(created.status(), await created.text()).toBe(201);
	const { worksite } = (await created.json()) as { worksite: { id: string } };
	const headers = { [activeWorksiteHeaderName]: worksite.id };
	await request.put('/api/worksite', { headers, data: { name: testId('Edits') } });
	const contacts = [{ name: 'Ada Example' }, { name: 'Bea Example' }];
	const added = await request.post('/api/workers', { headers, data: contacts });
	expect(added.ok(), await added.text()).toBeTruthy();
	const { workers } = (await (await request.get('/api/dataset', { headers })).json()) as {
		workers: { id: string; name: string }[];
	};
	const idOf = (name: string) => workers.find((worker) => worker.name === name)!.id;
	return { id: worksite.id, headers, idOf };
}

async function open(browser: Browser, baseURL: string, id: string, path: string): Promise<Page> {
	const context = await browser.newContext({ baseURL, viewport: { width: 1440, height: 900 } });
	await context.addInitScript(
		([key, value]) => {
			window.wobbleSkipSplash = true;
			if (!localStorage.getItem(key)) localStorage.setItem(key, value);
		},
		[activeWorksiteStorageKey, id] as const
	);
	const page = await context.newPage();
	await page.goto(path);
	return page;
}

const cell = (page: Page, name: string) =>
	page.getByRole('button', { name: `Edit assessment for ${name}` });

async function assess(page: Page, name: string, value: string) {
	await cell(page, name).click();
	await page.getByRole('menuitemradio', { name: value }).click();
}

test('a change that arrives while an Assessment is being saved is shown with it', async ({
	browser,
	baseURL,
	request
}) => {
	const { id, headers, idOf } = await makeWorksite(request);
	const page = await open(browser, baseURL!, id, '/workers');
	await expect(cell(page, 'Ada Example')).toBeVisible();

	let release!: () => void;
	const held = new Promise<void>((resolve) => (release = resolve));
	let saving = false;
	await page.route('**/api/workers/*', async (route) => {
		if (route.request().method() !== 'PATCH') return route.continue();
		saving = true;
		await held;
		await route.continue();
	});
	await assess(page, 'Ada Example', 'Leader');
	await expect.poll(() => saving).toBe(true);

	const incoming = await request.patch(`/api/workers/${idOf('Bea Example')}`, {
		headers,
		data: { field: 'assessment', value: 'Activist' }
	});
	expect(incoming.ok()).toBeTruthy();
	await page.evaluate((worksiteId) => {
		const detail = { worksiteId, lifecycleState: 'active' };
		window.dispatchEvent(new CustomEvent('wobble://sync-updated', { detail }));
	}, id);
	await expect(cell(page, 'Bea Example')).toHaveText('Activist');
	release();

	await expect(page.getByTestId('status-line')).toContainText('Saved');
	await expect(cell(page, 'Ada Example')).toHaveText('Leader');
	await expect(cell(page, 'Bea Example')).toHaveText('Activist');
	await page.getByTestId('status-line').getByRole('button', { name: 'Undo' }).click();
	await expect(cell(page, 'Ada Example')).toHaveText('Unassessed');
	await expect(cell(page, 'Bea Example')).toHaveText('Activist');
	await page.context().close();
});

test('an edit that takes a Worker out of the filter says so, and Undo brings the row back', async ({
	browser,
	baseURL,
	request
}) => {
	const { id } = await makeWorksite(request);
	const page = await open(browser, baseURL!, id, '/workers?f=assessment:Unassessed');
	await expect(cell(page, 'Ada Example')).toBeVisible();
	await assess(page, 'Ada Example', 'Leader');
	await expect(cell(page, 'Ada Example')).toHaveCount(0);
	await expect(cell(page, 'Bea Example')).toBeVisible();
	const status = page.getByTestId('status-line');
	await expect(status.getByTestId('status-outside-filters')).toHaveText('1 outside filters');
	await status.getByRole('button', { name: 'Undo' }).click();
	await expect(cell(page, 'Ada Example')).toHaveText('Unassessed');
	await page.context().close();
});

test('Workers, Overview and Mapping show an edited Assessment, and so does a reload', async ({
	browser,
	baseURL,
	request
}) => {
	const { id } = await makeWorksite(request);
	const page = await open(browser, baseURL!, id, '/workers');
	await assess(page, 'Ada Example', 'Leader');
	await expect(page.getByTestId('status-line')).toContainText('Saved');
	await expect(cell(page, 'Ada Example')).toHaveText('Leader');
	const rail = page.getByRole('navigation', { name: 'Worksite' });
	await rail.getByRole('link', { name: 'Overview', exact: true }).click();
	await expect(page).toHaveURL(/overview/);
	await expect(page.locator('[data-support-figure]')).toHaveText('50%');
	await rail.getByRole('link', { name: 'Mapping', exact: true }).click();
	const dot = page.getByRole('button', { name: /^Ada Example, Leader/ });
	await expect(dot).toBeAttached();
	await page.reload();
	await expect(dot).toBeAttached();
	await page.context().close();
});
