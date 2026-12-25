import type { APIRequestContext, Page } from '@playwright/test';
import { call } from './calls.ts';
import { addAttribute, attributeRowByName, saveAll } from './configuration-outline.ts';
import { expect, test } from './fixtures.ts';
import { openConfiguration, openMapping, openOverview, openWorkers } from './pages.ts';

/**
 * Configuration does not offer a text Attribute yet, but one can arrive from another device.
 * Workers show it; the other pages work as if it were not there, and a save keeps it.
 */

const nickname = { id: 'nick', name: 'Nickname', kind: 'text', options: [] };
const role = {
	id: 'role',
	name: 'Role',
	kind: 'category',
	options: [{ id: 'cook', value: 'Cook' }]
};

async function seed(request: APIRequestContext): Promise<string> {
	// First in the list, where a page that opens on the first Attribute would meet it.
	const saved = await call(request, 'saveAttributes', [nickname, role]);
	expect(saved.ok(), await saved.text()).toBeTruthy();
	const created = await call(request, 'createWorker', {
		name: 'Ada Example',
		email: '',
		phone: '',
		assessment: 'Supporter',
		attributes: { nick: 'Addie', role: 'cook' },
		agitations: [],
		languages: [],
		relationships: [],
		notes: []
	});
	expect(created.status(), await created.text()).toBe(201);
	return (await created.json()).worker.id as string;
}

async function expectHidden(page: Page) {
	await expect(page.getByText(/Nickname|Addie/)).toHaveCount(0);
}

test('a text Attribute shows on Workers only, and saves keep it', async ({ page, request }) => {
	const ada = await seed(request);

	await openOverview(page);
	await page.locator(`circle[data-worker-id="${ada}"]`).dispatchEvent('mouseenter');
	await expect(page.locator('[data-bullseye-callout]')).toContainText('Role');
	await expectHidden(page);

	await openMapping(page);
	await page.getByRole('button', { name: 'Group', exact: true }).click();
	await page.getByRole('button', { name: 'Group by' }).click();
	await expect(page.getByRole('option', { name: 'Role' })).toBeVisible();
	await expectHidden(page);

	await openWorkers(page);
	await expect(page.getByRole('columnheader', { name: 'Role' })).toBeVisible();
	await page.getByRole('checkbox', { name: 'Select Ada Example' }).check();
	await page.getByRole('button', { name: 'Edit', exact: true }).click();
	await expect(page.getByRole('menuitem', { name: 'Role' })).toBeVisible();
	await expect(page.getByRole('menu').getByText('Nickname')).toHaveCount(0);
	await page.keyboard.press('Escape');
	await page.getByRole('gridcell', { name: /^Name for Ada Example/ }).click();
	await expect(page.getByTestId('record-panel').getByText('Role')).toBeVisible();
	await expect(page.getByRole('columnheader', { name: 'Nickname' })).toBeVisible();
	await expect(page.getByTestId('record-panel').getByText('Addie')).toBeVisible();

	await page.getByRole('button', { name: 'Import contacts' }).click();
	const importer = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'contacts.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from('Name,Nickname\nBo Example,Bee\n')
	});
	await expect(importer.getByText('1 of 2 columns mapped')).toBeVisible();
	await expect(importer.getByRole('group').getByText('Role')).toBeVisible();
	await expect(importer.getByRole('group').getByText('Nickname')).toHaveCount(0);

	await openConfiguration(page);
	await expect(attributeRowByName(page, 'Role')).toHaveAttribute('aria-expanded', 'true');
	await expect(attributeRowByName(page, 'Role')).toHaveAttribute('tabindex', '0');
	await expectHidden(page);

	await addAttribute(page, 'Team');
	await saveAll(page);
	const { attributes, workers } = await (await call(request, 'loadDataset')).json();
	expect(attributes.map((attribute: { name: string }) => attribute.name)).toEqual([
		'Nickname',
		'Role',
		'Team'
	]);
	expect(workers[0].attributes.nick).toBe('Addie');
});
