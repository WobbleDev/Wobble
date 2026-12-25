import type { APIRequestContext, Page } from '@playwright/test';
import { call } from './calls.ts';
import {
	addAttribute,
	addAttributeForm,
	addAttributeTrigger,
	attributeRowByName,
	saveAll,
	workerColumn
} from './configuration-outline.ts';
import { expect, test } from './fixtures.ts';
import { openConfiguration, openMapping, openOverview, openWorkers } from './pages.ts';

/**
 * A text Attribute is added in Configuration and filled in on Workers. It holds no values,
 * so grouping, filters, Overview and import work as if it were not there.
 */

const FIELD = 'Shift lead';

const nickname = { id: 'nick', name: 'Nickname', kind: 'text', options: [] };
const role = {
	id: 'role',
	name: 'Role',
	kind: 'category',
	options: [{ id: 'cook', value: 'Cook' }]
};

type Stored = {
	worksite: { id: string };
	attributes: { name: string }[];
	workers: { attributes: Record<string, string> }[];
};

async function createAda(request: APIRequestContext, attributes: Record<string, string>) {
	const created = await call(request, 'createWorker', {
		name: 'Ada Example',
		email: '',
		phone: '',
		assessment: 'Supporter',
		attributes,
		agitations: [],
		languages: [],
		relationships: [],
		notes: []
	});
	expect(created.status(), await created.text()).toBe(201);
	return (await created.json()).worker.id as string;
}

async function dataset(request: APIRequestContext) {
	return (await call(request, 'loadDataset')).json();
}

/** A new Worksite comes with starter Attributes. */
async function clearAttributes(request: APIRequestContext) {
	const cleared = await call(request, 'saveAttributes', []);
	expect(cleared.ok(), await cleared.text()).toBeTruthy();
}

async function addTextField(page: Page, name: string) {
	const column = workerColumn(page);
	await addAttributeTrigger(column).click();
	const form = addAttributeForm(column);
	await form.getByLabel('Display name').fill(name);
	await form.getByRole('button', { name: /^Attribute type: Single-Select/ }).click();
	await page.getByRole('option', { name: /^Text/ }).click();
	await expect(form.getByText('One short text per Worker.').first()).toBeVisible();
	await form.getByRole('button', { name: 'Add attribute', exact: true }).click();
	await expect(attributeRowByName(page, name)).toBeFocused();
}

async function openAdaRecord(page: Page) {
	await page.getByRole('gridcell', { name: /^Name for Ada Example/ }).click();
	return page.getByTestId('record-panel');
}

test('a text field is added, filled in, renamed and deleted', async ({ page, request }) => {
	await clearAttributes(request);
	await createAda(request, {});
	await page.setViewportSize({ width: 1440, height: 900 });
	await openConfiguration(page);
	await addTextField(page, FIELD);

	// Unsaved, it warns before leaving like any other change.
	await page.getByRole('link', { name: 'Workers', exact: true }).click();
	await page.getByRole('alertdialog').getByRole('button', { name: 'Keep editing' }).click();
	await saveAll(page);

	await openWorkers(page);
	const panel = await openAdaRecord(page);
	await panel.getByRole('button', { name: `Edit ${FIELD}` }).click();
	const popover = page.locator('[data-slot="popover-content"]');
	await popover.getByRole('textbox', { name: FIELD }).fill('Grace Example');
	await popover.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(page.getByRole('row', { name: /Ada Example/ })).toContainText('Grace Example');
	await page.reload();
	await expect(page.getByRole('row', { name: /Ada Example/ })).toContainText('Grace Example');

	await openConfiguration(page);
	// The only Attribute, so list and detail opens it.
	const detail = page.getByTestId('attribute-detail');
	await expect(detail).toContainText('One short text per Worker.');
	await expect(attributeRowByName(page, FIELD)).toContainText('1 Worker');
	// A saved text keeps its Type, and has no values to add.
	await expect(detail.getByRole('button', { name: /^Switch from/ })).toHaveCount(0);
	await expect(detail.getByRole('textbox')).toHaveCount(0);
	await detail.getByRole('button', { name: `Rename ${FIELD}` }).click();
	await detail.getByRole('textbox', { name: 'Name' }).fill('Floor lead');
	await detail.getByRole('textbox', { name: 'Name' }).press('Enter');
	await saveAll(page);
	await openWorkers(page);
	await expect(page.getByRole('columnheader', { name: 'Floor lead' })).toBeVisible();

	await openConfiguration(page);
	await attributeRowByName(page, 'Floor lead').hover();
	await page.getByRole('button', { name: 'Delete Floor lead' }).click();
	await page.getByRole('button', { name: 'Delete attribute' }).click();
	await page.getByRole('button', { name: 'Save all', exact: true }).click();
	const preview = page.getByRole('alertdialog');
	await expect(preview).toContainText('Text on 1 Worker is deleted.');
	await preview.getByRole('button', { name: /^Save/ }).click();
	await expect(page.getByRole('button', { name: 'Save all', exact: true })).toHaveCount(0);
	const saved = await dataset(request);
	expect(saved.attributes).toEqual([]);
	expect(saved.workers[0].attributes).toEqual({});
});

test('the Type can change until the first Save, and moves like any other row', async ({
	page,
	request
}) => {
	const saved = await call(request, 'saveAttributes', [role]);
	expect(saved.ok(), await saved.text()).toBeTruthy();
	// Narrow enough for the tree, where each row carries its Type control.
	await page.setViewportSize({ width: 800, height: 900 });
	await openConfiguration(page);

	// A saved choice Attribute is offered only the other choice Type.
	const roleRow = attributeRowByName(page, 'Role');
	await roleRow.getByRole('button', { name: 'Switch from Single-Select to Multi-Select' }).click();
	await expect(
		roleRow.getByRole('button', { name: 'Switch from Multi-Select to Single-Select' })
	).toBeVisible();
	await page.getByRole('button', { name: 'Discard', exact: true }).click();

	await addAttribute(page, 'Team', { type: 'multi' });
	const team = attributeRowByName(page, 'Team');
	await team.getByRole('button', { name: 'Switch from Multi-Select to Text' }).click();
	await expect(
		team.getByRole('button', { name: 'Switch from Text to Single-Select' })
	).toBeVisible();

	// In the narrow tree, it has nothing to unfold.
	await page.setViewportSize({ width: 500, height: 900 });
	await expect(team.getByTitle(/^Text: /)).toHaveCount(1);
	await expect(team).not.toContainText('One short text per Worker.');
	await page.setViewportSize({ width: 800, height: 900 });

	await team.getByRole('button', { name: /^Reorder Team/ }).press('ArrowUp');
	await expect(page.getByTestId('attribute-row').first()).toContainText('Team');
	await saveAll(page);
	await expect(team.getByRole('button', { name: /^Switch from/ })).toHaveCount(0);
	const { attributes } = await dataset(request);
	expect(attributes.map(({ name, kind }: { name: string; kind: string }) => [name, kind])).toEqual([
		['Team', 'text'],
		['Role', 'category']
	]);
});

test('grouping, Overview and import leave a text Attribute out', async ({ page, request }) => {
	// First in the list, where a page that opens on the first Attribute would meet it.
	const saved = await call(request, 'saveAttributes', [nickname, role]);
	expect(saved.ok(), await saved.text()).toBeTruthy();
	const ada = await createAda(request, { nick: 'Addie', role: 'cook' });
	const expectHidden = () => expect(page.getByText(/Nickname|Addie/)).toHaveCount(0);

	await openOverview(page);
	await page.locator(`circle[data-worker-id="${ada}"]`).dispatchEvent('mouseenter');
	await expect(page.locator('[data-bullseye-callout]')).toContainText('Role');
	await expectHidden();

	await openMapping(page);
	await page.getByRole('button', { name: 'Group', exact: true }).click();
	await page.getByRole('button', { name: 'Group by' }).click();
	await expect(page.getByRole('option', { name: 'Role' })).toBeVisible();
	await expectHidden();

	await openWorkers(page);
	await page.getByRole('checkbox', { name: 'Select Ada Example' }).check();
	await page.getByRole('button', { name: 'Edit', exact: true }).click();
	await expect(page.getByRole('menuitem', { name: 'Role' })).toBeVisible();
	await expect(page.getByRole('menu').getByText('Nickname')).toHaveCount(0);
	await page.keyboard.press('Escape');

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
});

test('a Worksite with only a text field has the usual empty states', async ({ page, request }) => {
	await clearAttributes(request);
	await createAda(request, {});
	// The Overview's numbers count up, so read them without motion.
	await page.emulateMedia({ reducedMotion: 'reduce' });
	const emptyStates = async () => {
		await openOverview(page);
		const overview = await page.locator('#main-content').innerText();
		await openMapping(page);
		await expect(page.getByRole('region', { name: 'Map table' })).toContainText('Ada Example');
		const mapping = await page.locator('#main-content').innerText();
		return { overview, mapping };
	};
	const without = await emptyStates();
	const saved = await call(request, 'saveAttributes', [nickname]);
	expect(saved.ok(), await saved.text()).toBeTruthy();
	expect(await emptyStates()).toEqual(without);
});

for (const field of [
	{ id: 'late', name: 'Late field', kind: 'text', options: [] },
	{ id: 'late', name: 'Late field', kind: 'category', options: [{ id: 'one', value: 'One' }] }
]) {
	test(`a ${field.kind} field another device adds while Configuration is open survives a save`, async ({
		page,
		request
	}) => {
		const stored = async () => (await (await call(request, 'loadDataset')).json()) as Stored;
		const arrive = async () => {
			const { worksite } = await stored();
			await page.evaluate((worksiteId) => {
				window.dispatchEvent(new CustomEvent('wobble://sync-updated', { detail: { worksiteId } }));
			}, worksite.id);
		};
		expect((await call(request, 'saveAttributes', [nickname, role])).ok()).toBeTruthy();
		await page.setViewportSize({ width: 1440, height: 900 });
		await openConfiguration(page);
		const detail = page.getByTestId('attribute-detail');
		const rename = async (from: string, to: string) => {
			const toggle = page.getByRole('button', { name: `Toggle values for ${from}` });
			if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click();
			await detail.getByRole('button', { name: `Rename ${from}` }).click();
			await detail.getByRole('textbox', { name: 'Name' }).fill(to);
			await page.keyboard.press('Enter');
		};
		await rename('Role', 'Job');

		// The other device adds a field, fills it in, and removes the Nickname.
		const value = field.kind === 'text' ? 'Important' : 'one';
		expect((await call(request, 'saveAttributes', [role, field])).ok()).toBeTruthy();
		await createAda(request, { role: 'cook', late: value });

		// Saved before the page has heard of it: refused, and the edit stays.
		await page.getByRole('button', { name: 'Save all', exact: true }).click();
		await expect(page.getByText(/Your draft is still here/)).toBeVisible();
		await expect(attributeRowByName(page, 'Late field')).toBeVisible();
		await expect(attributeRowByName(page, 'Nickname')).toHaveCount(0);
		await expect(attributeRowByName(page, 'Job')).toBeVisible();

		await saveAll(page);
		let after = await stored();
		expect(after.attributes.map(({ name }) => name)).toEqual(['Job', 'Late field']);
		expect(after.workers[0].attributes).toEqual({ role: 'cook', late: value });

		// With nothing unsaved, it appears and goes as Sync brings it, and nothing needs saving.
		const more = { id: 'more', name: 'One more', kind: 'text', options: [] };
		const job = { ...role, name: 'Job' };
		expect((await call(request, 'saveAttributes', [job, field, more])).ok()).toBeTruthy();
		await arrive();
		await expect(attributeRowByName(page, 'One more')).toBeVisible();
		await expect(page.getByRole('button', { name: 'Save all', exact: true })).toHaveCount(0);
		expect((await call(request, 'saveAttributes', [job, field])).ok()).toBeTruthy();
		await arrive();
		await expect(attributeRowByName(page, 'One more')).toHaveCount(0);
		await rename('Job', 'Post');
		await saveAll(page);
		after = await stored();
		expect(after.attributes.map(({ name }) => name)).toEqual(['Post', 'Late field']);
	});
}

test('dragging a value onto a text field says why it cannot go there', async ({
	page,
	request
}) => {
	expect((await call(request, 'saveAttributes', [nickname, role])).ok()).toBeTruthy();
	await page.setViewportSize({ width: 1440, height: 900 });
	await openConfiguration(page);
	await page.getByRole('button', { name: 'Toggle values for Role' }).click();
	const handle = (await page.locator('[data-placement-handle="cook"]').boundingBox())!;
	const text = (await page.getByTitle('Nickname', { exact: true }).boundingBox())!;
	await page.mouse.move(handle.x + 5, handle.y + 5);
	await page.mouse.down();
	await page.mouse.move(text.x + 10, text.y + 8, { steps: 8 });
	await expect(page.getByTestId('placement-refusal')).toHaveText('A text field has no values.');
	await page.mouse.up();
	await expect(page.getByRole('button', { name: 'Save all', exact: true })).toHaveCount(0);
});
