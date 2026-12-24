import { randomUUID } from 'node:crypto';
import { type APIRequestContext, type Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { waitForMapReady } from './map.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { call } from './calls.ts';

async function seed(request: APIRequestContext) {
	const teamId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: teamId, name: 'Team', kind: 'category', options: ['Shipping', 'Support'] }
		])
	);
	expect(configured.ok()).toBeTruthy();
	const people = [
		{ name: 'Ada', assessment: 'Leader', team: 'Shipping' },
		{ name: 'Bo', assessment: 'Supporter', team: 'Shipping' },
		{ name: 'Cy', assessment: 'Hostile', team: undefined }
	] as const;
	const ids: string[] = [];
	for (const person of people) {
		const created = await call(request, 'createWorker', {
			name: person.name,
			email: '',
			phone: '',
			assessment: person.assessment,
			attributes: wireWorkerAttributes({ [teamId]: person.team ?? '' }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
		ids.push((await created.json()).worker.id);
	}
	const related = await call(
		request,
		'saveWorker',
		{
			name: 'Ada',
			email: '',
			phone: '',
			assessment: 'Leader',
			attributes: wireWorkerAttributes({ [teamId]: 'Shipping' }),
			agitations: [],
			languages: [],
			relationships: [ids[1]],
			notes: []
		},
		{ id: ids[0] }
	);
	expect(related.ok()).toBeTruthy();
	return { ids };
}

async function showTable(page: Page) {
	await expect(page.getByRole('region', { name: 'Map table' })).toBeAttached();
}

test('there is no visible Map/Table toggle and the table takes no layout space', async ({
	page,
	request
}) => {
	await seed(request);
	await page.goto('/mapping');
	await expect(page.getByRole('group', { name: 'Mapping presentation' })).toHaveCount(0);
	const box = await page.getByTestId('mapping-table').boundingBox();
	expect(box === null || (box.width <= 1 && box.height <= 1)).toBe(true);
});

test('keyboard users can Tab to the skip link and jump to the table', async ({
	page,
	request,
	browserName
}) => {
	await seed(request);
	await page.goto('/mapping');
	await waitForMapReady(page);
	const skip = page.getByRole('link', { name: 'Skip to map data table' });
	await expect(skip).toHaveCount(1);
	await expect(skip).not.toHaveAttribute('tabindex');

	// Playwright's WebKit Tab reaches buttons but never links (the WKWebView tabFocusesLinks
	// default), and Option does not change that in the harness, so no press lands on the skip
	// link there and the tab order stays a Chromium check. WebKit still proves the link is
	// focusable and that Enter jumps from it to the table.
	if (browserName === 'webkit') {
		await skip.focus();
	} else {
		let reached = false;
		for (let step = 0; step < 30; step += 1) {
			await page.keyboard.press('Tab');
			if (await skip.evaluate((link) => link === document.activeElement)) {
				reached = true;
				break;
			}
		}
		expect(reached, 'the skip link is reachable by Tab within 30 presses').toBe(true);
	}
	await expect(skip).toBeFocused();
	const box = await skip.boundingBox();
	expect(box !== null && box.width > 1 && box.height > 1).toBe(true);

	await page.keyboard.press('Enter');
	await expect(page.getByTestId('mapping-table')).toBeFocused();
});

test('nothing inside the map table is a keyboard tab stop', async ({ page, request }) => {
	await seed(request);
	await page.goto('/mapping');
	await waitForMapReady(page);
	await expect(page.locator('[data-map-table-row]')).toHaveCount(3);
	// Rows and sort controls are readable by assistive tech but never take a Tab
	// stop: the table is a screen-reader-only reading, not a visible surface.
	await expect(page.locator('#mapping-table [tabindex="0"]')).toHaveCount(0);

	for (let step = 0; step < 24; step += 1) {
		await page.keyboard.press('Tab');
		const inTable = await page.evaluate(() =>
			Boolean(document.activeElement?.closest('#mapping-table'))
		);
		expect(inTable, `tab stop ${step + 1} entered the map table`).toBe(false);
	}
});

test('hiding an Assessment in the key removes its rows', async ({ page, request }) => {
	await seed(request);
	await page.goto('/mapping');
	await showTable(page);
	await expect(page.locator('[data-map-table-row]')).toHaveCount(3);
	await page.getByRole('button', { name: 'Hostile, 1 worker, shown' }).click();
	await expect(page.locator('[data-map-table-row]')).toHaveCount(2);
	await expect(page.getByRole('cell', { name: 'Cy', exact: true })).toHaveCount(0);
});

test('a row opens the record panel', async ({ page, request }) => {
	await seed(request);
	await page.goto('/mapping');
	await showTable(page);
	await page.locator('[data-map-table-row]').filter({ hasText: 'Ada' }).dispatchEvent('click');
	await expect(page.getByRole('region', { name: 'Worker details' })).toBeVisible();
	await expect(page.getByRole('region', { name: 'Worker details' })).toContainText('Ada');
});

test('headers sort by keyboard', async ({ page, request }) => {
	await seed(request);
	await page.goto('/mapping');
	await showTable(page);
	const header = page.getByRole('columnheader', { name: 'Worker' });
	const button = header.getByRole('button');
	await button.focus();
	await button.press('Enter');
	await expect(header).toHaveAttribute('aria-sort', 'descending');
});

test('filtering out the selected worker closes the record panel', async ({ page, request }) => {
	await seed(request);
	await page.goto('/mapping');
	await showTable(page);
	await page.locator('[data-map-table-row]').filter({ hasText: 'Cy' }).dispatchEvent('click');
	await expect(page.getByRole('region', { name: 'Worker details' })).toBeVisible();
	await page.getByRole('button', { name: 'Hostile, 1 worker, shown' }).click();
	await expect(page.getByRole('region', { name: 'Worker details' })).toHaveCount(0);
	await expect(page.locator('[data-map-table-row]').filter({ hasText: 'Cy' })).toHaveCount(0);
});
