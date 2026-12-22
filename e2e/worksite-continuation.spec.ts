import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { createWorker, readDataset } from './api.ts';
import { wireDefinitions } from './answer-wire.ts';

test('the Worksite menu counts agree with each Worksite, and an empty one offers the first Worker', async ({
	page,
	request,
	activeWorksite
}) => {
	// A worker names every defined Attribute, so the seed defines none.
	const defined = await request.put('/api/attributes', { data: wireDefinitions([]) });
	expect(defined.ok()).toBeTruthy();
	await createWorker(request, { name: 'Worker 01' });
	await createWorker(request, { name: 'Worker 02' });
	const inActive = (await readDataset(request)).workers.length;
	expect(inActive).toBe(2);

	await page.goto('/overview');
	await appReady(page);
	const created = page.waitForResponse(
		(response) => response.url().endsWith('/api/worksite') && response.request().method() === 'POST'
	);
	await page.getByRole('button', { name: `Active Worksite: ${activeWorksite.name}` }).click();
	await page.getByRole('menuitem', { name: 'New Worksite' }).click();
	const empty = (await (await created).json()).worksite;
	await page
		.getByRole('dialog', { name: 'Set up your worksite' })
		.getByRole('button', { name: 'Skip setup' })
		.click();

	await page.getByRole('button', { name: `Active Worksite: ${empty.name}` }).click();
	const row = (name: string) =>
		page.getByRole('menuitem', { name, exact: false }).filter({ hasText: name });
	await expect(row(activeWorksite.name).locator('[data-worksite-count]')).toHaveText(
		String(inActive)
	);
	await expect(row(empty.name).locator('[data-worksite-count]')).toHaveText('0');
	await page.keyboard.press('Escape');

	await page.setViewportSize({ width: 1024, height: 640 });
	await page.getByRole('link', { name: 'Add first worker' }).click();
	await expect(page).toHaveURL('/workers');
	await expect(page.getByTestId('new-worker-row')).toBeVisible();
	const name = page.getByPlaceholder('Add name');
	await expect(name).toBeFocused();
	const placeholder = page
		.getByTestId('new-worker-row')
		.getByText('Unnamed worker', { exact: true });
	await expect(placeholder).toBeVisible();
	await page.evaluate(() => document.fonts.ready);
	expect(
		await placeholder.evaluate((label) => label.scrollWidth - label.clientWidth)
	).toBeLessThanOrEqual(1);
	await name.press('Escape');
	await expect(page.getByTestId('new-worker-row')).toHaveCount(0);
	await expect(page.getByRole('button', { name: 'New Worker', exact: true })).toBeFocused();
	await page.goBack();
	await expect(page.getByRole('link', { name: 'Add first worker' })).toBeVisible();
	await page.goForward();
	await expect(page.getByRole('button', { name: 'Add first worker' })).toBeVisible();
	await page.reload();
	await appReady(page);
	await expect(page.getByRole('button', { name: 'Add first worker' })).toBeVisible();
	await expect(page.getByRole('button', { name: 'Import contacts' })).toBeVisible();
});

test('the first Worker from Mapping opens in the narrow sheet and saves only on confirmation', async ({
	page,
	request
}) => {
	await page.setViewportSize({ width: 390, height: 844 });
	await page.goto('/mapping');
	await appReady(page);
	await page.getByRole('link', { name: 'Add first worker' }).click();
	await expect(page).toHaveURL('/workers');
	const name = page.getByPlaceholder('Add name');
	await expect(name).toBeFocused();
	expect((await readDataset(request)).workers).toHaveLength(0);
	await name.fill('Avery Hill');
	await name.press('Enter');
	await expect(page.getByTestId('new-worker-row')).toHaveCount(0);
	expect((await readDataset(request)).workers.map((worker) => worker.name)).toEqual(['Avery Hill']);
	await page.goto('/workers?add=first');
	await appReady(page);
	await expect(page).toHaveURL('/workers');
	await expect(page.getByTestId('new-worker-row')).toHaveCount(0);
	await expect(page.getByRole('row', { name: /Avery Hill/ })).toBeVisible();
});
