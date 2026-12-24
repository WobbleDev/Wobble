import { expect, test } from './fixtures.ts';
import { createWorkerWithIds } from './api.ts';
import { appReady } from './page-ready.ts';
import { waitForMapInteraction } from './map.ts';
import { call } from './calls.ts';

test.use({ reducedMotion: 'reduce' });

test('Workers, Add relationship and Mapping find the same names and keep distinct records', async ({
	page,
	request
}) => {
	const configured = await call(request, 'saveAttributes', []);
	expect(configured.ok()).toBeTruthy();
	const names = ['María O’Neill', "Maria O'Neill"];
	for (const name of [...names, 'Remy Park']) await createWorkerWithIds(request, { name });

	await page.goto('/workers');
	await appReady(page);
	const search = page.getByRole('searchbox', { name: 'Search Name' });
	const query = "  MARIA  O'NEI  ";
	await search.fill(query);
	const matches = page.locator('tbody tr[data-worker-id]');
	await expect(matches).toHaveCount(2);
	for (const name of names) await expect(matches.filter({ hasText: name })).toHaveCount(1);
	expect(page.url()).not.toMatch(/[?&](q|sel|worker)=/);
	await search.clear();

	await page.getByRole('gridcell', { name: 'Name for Remy Park: Remy Park', exact: true }).click();
	await page.getByRole('button', { name: 'Add relationship', exact: true }).click();
	await page.getByRole('searchbox', { name: 'Search workers to relate' }).fill(query);
	const options = page.getByRole('list', { name: 'Workers you can relate' }).getByRole('button');
	await expect(options).toHaveCount(2);
	for (const name of names) await expect(options.filter({ hasText: name })).toHaveCount(1);

	await page.goto('/mapping');
	await waitForMapInteraction(page);
	const find = page.getByRole('searchbox', { name: 'Find a worker' });
	await find.fill(query);
	const results = page.getByTestId('map-search-results').getByRole('button');
	await expect(results).toHaveCount(2);
	for (const name of names) await expect(results.filter({ hasText: name })).toHaveCount(1);
	await find.press('ArrowDown');
	await expect(results.first()).toBeFocused();
	expect(page.url()).not.toMatch(/[?&](q|sel|worker)=/);
});
