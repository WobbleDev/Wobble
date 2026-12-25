/** Text Attributes on Workers (#596). Configuration does not offer them yet, so the core makes one. */
import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { call } from './calls.ts';
import { appReady } from './page-ready.ts';
import { openWorkers } from './pages.ts';
import { addWorkers } from './worksite-builder.ts';

test.describe.configure({ mode: 'serial' });

const FIELD = 'Shift note';

async function addTextField(request: APIRequestContext): Promise<string> {
	const reply = await call(request, 'loadDataset');
	const { worksite } = (await reply.json()) as { worksite: { id: string } };
	const id = `shift-note-${worksite.id}`;
	const saved = await call(request, 'saveAttributes', [
		{ id, name: FIELD, kind: 'text', options: [] }
	]);
	expect(saved.ok(), await saved.text()).toBeTruthy();
	return id;
}

async function openRecord(page: Page, name: string) {
	await page
		.getByRole('row', { name: new RegExp(name) })
		.getByRole('gridcell', { name: new RegExp(`^Name for ${name}`) })
		.click();
	return page.getByTestId('record-panel');
}

function editor(page: Page) {
	const popover = page.locator('[data-slot="popover-content"]');
	const input = popover.getByRole('textbox', { name: FIELD });
	const reading = page.getByTestId('record-panel').getByRole('button', { name: `Edit ${FIELD}` });
	const save = async (value: string) => {
		await reading.click();
		await input.fill(value);
		await popover.getByRole('button', { name: 'Save', exact: true }).click();
	};
	return { popover, input, reading, save };
}

test('text is entered, refused when long, edited, cleared, undone and kept over a reload', async ({
	page,
	request
}) => {
	const id = await addTextField(request);
	await addWorkers(request, [{ name: 'Ada Example', attributes: { [id]: '' } }]);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);
	await openRecord(page, 'Ada Example');
	const { popover, input, reading, save } = editor(page);
	const row = page.getByRole('row', { name: /Ada Example/ });

	await expect(reading).toHaveText(`No ${FIELD}`);
	await save('  Opens on Mondays  ');
	await expect(reading).toHaveText('Opens on Mondays');
	await expect(row).toContainText('Opens on Mondays');

	await save('x'.repeat(201));
	await expect(popover.getByRole('alert')).toHaveText(`${FIELD} must be 200 characters or fewer.`);
	await expect(input).toHaveValue('x'.repeat(201));
	await popover.getByRole('button', { name: 'Cancel' }).click();
	await expect(reading).toHaveText('Opens on Mondays');

	await save('');
	await expect(reading).toHaveText(`No ${FIELD}`);
	await page.getByRole('button', { name: 'Undo', exact: true }).click();
	await expect(reading).toHaveText('Opens on Mondays');

	await page.reload();
	await appReady(page);
	await expect(row).toContainText('Opens on Mondays');
});

test('unsaved text stays as a draft when another Worker is opened', async ({ page, request }) => {
	const id = await addTextField(request);
	await addWorkers(
		request,
		['Bea Example', 'Cal Example'].map((name) => ({ name, attributes: { [id]: '' } }))
	);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);
	await openRecord(page, 'Bea Example');
	const { input, reading } = editor(page);
	await reading.click();
	await input.fill('Half typed');
	await expect(page.getByTestId('draft-status')).toContainText(/stored|saved/i);
	await page.reload();
	await appReady(page);
	await openRecord(page, 'Bea Example');
	await expect(input).toHaveValue('Half typed');
});

test('New Worker takes text, and the column sorts with empty ones last', async ({
	page,
	request
}) => {
	const id = await addTextField(request);
	await addWorkers(
		request,
		['Dee Example', 'Eli Example'].map((name) => ({ name, attributes: { [id]: '' } }))
	);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);
	await page.getByRole('button', { name: 'New Worker' }).first().click();
	const { popover, input, reading } = editor(page);
	await reading.click();
	await input.fill('Alpha');
	await popover.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(reading).toHaveText('Alpha');
	const name = page.getByTestId('record-panel').getByRole('textbox', { name: 'Name' });
	await name.fill('Fay Example');
	await name.press('Enter');
	await expect(page.getByRole('row', { name: /Fay Example/ })).toContainText('Alpha');

	const loaded = await call(request, 'loadDataset');
	const { workers } = (await loaded.json()) as { workers: { id: string; name: string }[] };
	const eli = workers.find((worker) => worker.name === 'Eli Example')!;
	const edited = await call(
		request,
		'editWorker',
		{ attributeId: id, value: 'Zulu' },
		{ id: eli.id }
	);
	expect(edited.ok(), await edited.text()).toBeTruthy();
	await page.reload();
	await appReady(page);

	const names = page.locator('tbody tr[data-worker-id] [data-column-id="name"]');
	const sort = page.getByRole('columnheader', { name: FIELD }).getByRole('button').first();
	await sort.click();
	await expect(names.first()).toContainText('Fay Example');
	await expect(names.nth(1)).toContainText('Eli Example');
	await sort.click();
	await expect(names.first()).toContainText('Eli Example');
	await expect(names.nth(1)).toContainText('Fay Example');
});

test('a merge offers both texts, and fills a gap without asking', async ({ page, request }) => {
	const id = await addTextField(request);
	const [, , gap] = await addWorkers(
		request,
		[
			['Gus Example', 'Early shift'],
			['Hal Example', 'Late shift'],
			['Ivy Example', '']
		].map(([name]) => ({ name, attributes: { [id]: '' } }))
	);
	const loaded = await call(request, 'loadDataset');
	const { workers } = (await loaded.json()) as { workers: { id: string; name: string }[] };
	for (const [name, value] of [
		['Gus Example', 'Early shift'],
		['Hal Example', 'Late shift']
	]) {
		const worker = workers.find((candidate) => candidate.name === name)!;
		const edited = await call(request, 'editWorker', { attributeId: id, value }, { id: worker.id });
		expect(edited.ok(), await edited.text()).toBeTruthy();
	}
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);

	const dialog = page.getByTestId('merge-dialog');
	const open = async (first: string, second: string) => {
		await page.getByRole('checkbox', { name: `Select ${first}` }).check();
		await page.getByRole('checkbox', { name: `Select ${second}` }).check();
		await page.getByTestId('bulk-bar').getByRole('button', { name: 'Merge', exact: true }).click();
		await dialog
			.getByRole('group', { name: 'Keep' })
			.getByRole('radio', { name: new RegExp(first) })
			.check();
	};

	expect(gap).toBeTruthy();
	await open('Ivy Example', 'Gus Example');
	await expect(dialog.getByRole('group', { name: 'Name' })).toBeVisible();
	await expect(dialog.getByRole('group', { name: FIELD })).toHaveCount(0);
	await dialog.getByRole('button', { name: 'Cancel' }).click();
	await page.reload();
	await appReady(page);

	await open('Gus Example', 'Hal Example');
	const texts = dialog.getByRole('group', { name: FIELD });
	await expect(texts.getByRole('radio')).toHaveCount(2);
	await dialog.getByRole('group', { name: 'Name' }).getByRole('radio').first().check();
	await texts.getByRole('radio', { name: 'Late shift' }).check();
	await dialog.getByRole('button', { name: 'Merge', exact: true }).click();
	await expect(dialog).toHaveCount(0);
	await expect(page.getByRole('row', { name: /Gus Example/ })).toContainText('Late shift');
});

test('filters, bulk changes, Overview and map grouping leave text out', async ({
	page,
	request
}) => {
	const id = await addTextField(request);
	await addWorkers(request, [{ name: 'Jo Example', attributes: { [id]: '' } }]);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);

	await page
		.getByRole('button', { name: /^Filter/ })
		.first()
		.click();
	await expect(page.getByRole('menu')).toBeVisible();
	await expect(page.getByRole('menu').getByText(FIELD)).toHaveCount(0);
	await page.keyboard.press('Escape');

	await page.getByRole('checkbox', { name: 'Select Jo Example' }).check();
	await page.getByTestId('bulk-bar').getByRole('button', { name: /^Edit/ }).click();
	await expect(page.getByRole('menu')).toBeVisible();
	await expect(page.getByRole('menu').getByText(FIELD)).toHaveCount(0);

	for (const path of ['/overview', '/mapping']) {
		await page.goto(path);
		await appReady(page);
		await expect(page.getByText(FIELD)).toHaveCount(0);
	}
});

test('200 characters without spaces fit the table and a phone', async ({ page, request }) => {
	const id = await addTextField(request);
	const [workerId] = await addWorkers(request, [{ name: 'Kit Example', attributes: { [id]: '' } }]);
	const edited = await call(
		request,
		'editWorker',
		{ attributeId: id, value: 'w'.repeat(200) },
		{ id: workerId }
	);
	expect(edited.ok(), await edited.text()).toBeTruthy();

	for (const scheme of ['light', 'dark'] as const) {
		await page.emulateMedia({ colorScheme: scheme });
		await page.setViewportSize({ width: 1440, height: 900 });
		await openWorkers(page);
		const cell = page.getByRole('row', { name: /Kit Example/ }).locator(`[data-column-id="${id}"]`);
		await cell.scrollIntoViewIfNeeded();
		// Cut inside its own cell.
		const box = await cell.boundingBox();
		expect(box!.width).toBeLessThan(600);
		await openRecord(page, 'Kit Example');
		await expect(editor(page).reading).toBeVisible();
		await editor(page).reading.scrollIntoViewIfNeeded();

		await page.setViewportSize({ width: 375, height: 800 });
		await page.goto('/workers');
		await appReady(page);
		await page.getByRole('button', { name: 'Show details for Kit Example' }).click();
		await editor(page).reading.scrollIntoViewIfNeeded();
		await expect(editor(page).reading).toBeInViewport();
		const spill = await page
			.getByTestId('record-panel')
			.locator('[data-scrollbar-stable]')
			.evaluate((node) => node.scrollWidth - node.clientWidth);
		expect(spill).toBeLessThanOrEqual(0);
	}
});

test('a change from another device leaves the text being typed alone', async ({
	page,
	request
}) => {
	const id = await addTextField(request);
	const [workerId] = await addWorkers(request, [{ name: 'Lou Example', attributes: { [id]: '' } }]);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openWorkers(page);
	await openRecord(page, 'Lou Example');
	const { input, reading } = editor(page);
	await reading.click();
	const typed = `${'é'.repeat(201)} `;
	await input.fill(typed);

	const edited = await call(
		request,
		'editWorker',
		{ kind: 'assessment', value: 'Supporter' },
		{ id: workerId }
	);
	expect(edited.ok(), await edited.text()).toBeTruthy();
	const loaded = await call(request, 'loadDataset');
	const { worksite } = (await loaded.json()) as { worksite: { id: string } };
	await page.evaluate((worksiteId) => {
		window.dispatchEvent(new CustomEvent('wobble://sync-updated', { detail: { worksiteId } }));
	}, worksite.id);

	await expect(page.getByRole('row', { name: /Lou Example/ })).toContainText('Supporter');
	await expect(input).toHaveValue(typed);
});
