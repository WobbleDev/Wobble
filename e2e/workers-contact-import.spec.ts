import { readFile } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';
import { appReady } from './page-ready.ts';
import { expect, test } from './fixtures.ts';
import { call, callInPage } from './calls.ts';

// The dialog's phone handling end to end: the preview promises exactly what the core
// stores, and a bad phone never blocks the row.
test('the import dialog cleans, flags and imports phone numbers', async ({ page }) => {
	await page.goto('/workers');
	await appReady(page);
	await page.getByRole('button', { name: 'Import contacts' }).click();

	const importer = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	await expect(importer).toBeVisible();
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'phone-numbers.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from(
			'Name,Phone\n' +
				'Ada Lovelace,5550100100\n' +
				'Grace Hopper,555.010.0100\n' +
				'Katherine Johnson,+1 555 010 0100\n' +
				'Dorothy Vaughan,\n' +
				'Mary Jackson,555-0101\n' +
				'Annie Easley,abc\n'
		)
	});

	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await expect(importer.getByRole('heading', { name: 'Review' })).toBeVisible();

	// Three separators and a country prefix all land on the stored shape.
	await expect(importer.getByText('(555) 010-0100', { exact: true })).toHaveCount(3);

	// An unusable value keeps its own text and says in words why it will not import.
	await expect(importer.getByText('555-0101', { exact: true })).toBeVisible();
	await expect(importer.getByText('Not a 10-digit number', { exact: true })).toHaveCount(2);

	// The row still comes in; only its phone does not.
	await expect(importer.getByText('Ready, phone left blank')).toHaveCount(2);
	await expect(importer.getByText('Ready', { exact: true })).toHaveCount(4);

	// Every row is on the review, row 7 included.
	const summary = importer.getByRole('status');
	await expect(summary).toContainText('2 rows have a phone that is not a 10-digit number');
	await expect(summary).toContainText('CSV rows 6 and 7');
	await expect(importer.getByText('Annie Easley')).toBeVisible();

	// A phone problem never blocks the import, and the completion counts the blanks.
	await importer.getByRole('button', { name: 'Import 6 contacts' }).click();
	const completed = importer.getByRole('status').filter({ hasText: 'Imported' });
	await expect(completed).toContainText('Imported 6 contacts.');
	await expect(completed).toContainText('2 phone numbers were left blank.');

	// What the preview promised is what the Worksite now holds.
	const { body: dataset } = await callInPage<{ workers: { name: string; phone: string }[] }>(
		page,
		'loadDataset'
	);
	const stored = Object.fromEntries(dataset.workers.map((worker) => [worker.name, worker.phone]));
	expect(stored).toEqual({
		'Ada Lovelace': '(555) 010-0100',
		'Grace Hopper': '(555) 010-0100',
		'Katherine Johnson': '(555) 010-0100',
		'Dorothy Vaughan': '',
		'Mary Jackson': '',
		'Annie Easley': ''
	});
});

test('a row without a Name still reads as skipped and never blocks the import', async ({
	page
}) => {
	await page.goto('/workers');
	await appReady(page);
	await page.getByRole('button', { name: 'Import contacts' }).click();

	const importer = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'missing-name.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from('Name,Phone\n,abc\nAda Lovelace,5550100100\n')
	});

	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await expect(importer.getByText('Skipped: Name required')).toBeVisible();
	await expect(importer.getByText('Ready', { exact: true })).toBeVisible();
	await expect(importer.getByRole('button', { name: 'Import 1 contact' })).toBeEnabled();

	// The bad phone on the skipped row is still counted: the summary covers every row.
	const phoneSummary = importer
		.getByRole('status')
		.filter({ hasText: 'phone that is not a 10-digit number' });
	await expect(phoneSummary).toContainText('1 row has a phone that is not a 10-digit number');
	await expect(phoneSummary).toContainText('CSV row 2');

	// It never comes in, so it also never counts as a phone left blank by the import.
	await importer.getByRole('button', { name: 'Import 1 contact' }).click();
	const completed = importer.getByRole('status').filter({ hasText: 'Imported' });
	await expect(completed).toContainText('Imported 1 contact.');
	await expect(completed).not.toContainText('left blank');
});

async function openImporter(page: import('@playwright/test').Page) {
	await page.goto('/workers');
	await appReady(page);
	await page.getByRole('button', { name: 'Import contacts' }).click();
	return page.getByRole('dialog', { name: 'Import contacts from CSV' });
}

test('later problems stay inspectable, with source rows, samples and a download without values', async ({
	page
}) => {
	const lines = Array.from({ length: 60 }, (_, index) =>
		index % 10 === 9
			? `,555-01${String(index).padStart(2, '0')}`
			: `Worker ${String(index + 1).padStart(2, '0')},5550100100`
	);
	const importer = await openImporter(page);
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'sixty.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from(`Name,Phone\n${lines.join('\n')}\n`)
	});

	// The Worksite and a sample of each mapped column are on Map columns before Review.
	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await expect(importer.getByText(/^Into /)).toBeVisible();
	await expect(importer.getByText('Sample: Worker 01 · Worker 02 · Worker 03')).toBeVisible();
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await expect(importer.getByRole('heading', { name: 'Review' })).toBeVisible();

	// All rows pages; a problem past the first page is one click away.
	await expect(importer.getByText('Page 1 of 3')).toBeVisible();
	await importer.getByRole('button', { name: 'Problems only (6)' }).click();
	await expect(importer.locator('tr[data-csv-row]')).toHaveCount(6);
	await expect(importer.locator('tr[data-csv-row="61"]')).toContainText('Skipped: Name required');

	// Skipped and blanked-phone rows read differently from each other.
	await importer.getByRole('button', { name: 'All rows (60)' }).click();
	await importer.getByRole('button', { name: 'Next page' }).click();
	await expect(importer.getByText('Page 2 of 3')).toBeVisible();
	await expect(importer.locator('tr[data-csv-row="31"]')).toContainText('Skipped: Name required');

	// The download names row, column and problem, and carries no cell text.
	const download = page.waitForEvent('download');
	await importer.getByRole('button', { name: 'Download problems' }).click();
	const path = await (await download).path();
	const csv = await readFile(path, 'utf8');
	expect(
		csv.startsWith('Row,Column,Problem\r\n11,Name,Name required\r\n11,Phone,Not a 10-digit number')
	).toBe(true);
	expect(csv).not.toMatch(/Worker|555/);
});

test('a CSV that is not UTF-8 is refused, and the corrected file can be chosen at once', async ({
	page
}) => {
	await page.goto('/workers');
	await appReady(page);
	await page.getByRole('button', { name: 'Import contacts' }).click();
	const importer = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	const choose = async (encoding: 'latin1' | 'utf8') => {
		const chooser = page.waitForEvent('filechooser');
		await importer.getByRole('button', { name: 'Choose file' }).click();
		// Semicolons, as a spreadsheet app set to Spanish may write.
		const buffer = Buffer.from('Name;Phone\r\nRené Example;5550100100\r\n', encoding);
		await (await chooser).setFiles({ name: 'workers.csv', mimeType: 'text/csv', buffer });
	};

	await choose('latin1');
	await expect(importer.getByRole('alert')).toContainText('Save it as CSV UTF-8');

	await choose('utf8');
	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await expect(importer.getByRole('alert')).toHaveCount(0);
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await importer.getByRole('button', { name: 'Import 1 contact' }).click();
	await expect(importer.getByRole('status').filter({ hasText: 'Imported' })).toBeVisible();
	const { body } = await callInPage<{ workers: { name: string }[] }>(page, 'loadDataset');
	expect(body.workers.map(({ name }) => name)).toContain('René Example');
});

test('the template download is headers only', async ({ page }) => {
	const importer = await openImporter(page);
	const download = page.waitForEvent('download');
	await importer.getByRole('button', { name: 'Download template' }).click();
	expect(await readFile(await (await download).path(), 'utf8')).toBe('Name,Phone,Email\r\n');
});

test('an import opens its created Workers, first row first', async ({ page }) => {
	const importer = await openImporter(page);
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'two.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from('Name,Phone\n,abc\nAda Lovelace,\nGrace Hopper,\n')
	});
	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await importer.getByRole('button', { name: 'Import 2 contacts' }).click();
	await expect(
		importer.getByRole('status').filter({ hasText: 'Imported 2 contacts.' })
	).toContainText('1 row was skipped.');
	await importer.getByRole('button', { name: 'View imported Workers' }).click();

	await expect(page.getByRole('dialog')).toHaveCount(0);
	await expect(
		page.getByTestId('record-panel').getByRole('heading', { name: 'Ada Lovelace' })
	).toBeVisible();
	// The table beside the card shows both Workers, so the second is one click away.
	await page
		.getByRole('row', { name: /Grace Hopper/ })
		.getByRole('gridcell', { name: 'Name for Grace Hopper: Grace Hopper', exact: true })
		.click();
	await expect(
		page.getByTestId('record-panel').getByRole('heading', { name: 'Grace Hopper' })
	).toBeVisible();
});

test('a vocabulary edit between review and commit blocks the import and creates nothing', async ({
	page,
	request
}) => {
	const name = `Worker ${randomUUID().slice(0, 8)}`;
	const importer = await openImporter(page);
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'one.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from(`Name,Phone\n${name},5550100100\n`)
	});
	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await importer.getByRole('button', { name: 'Review rows' }).click();
	await expect(importer.getByRole('button', { name: 'Import 1 contact' })).toBeEnabled();

	const dataset = (await (await call(request, 'loadDataset')).json()) as { attributes: unknown[] };
	const changed = await call(request, 'saveAttributes', [
		...dataset.attributes,
		{
			id: `stale-${randomUUID().slice(0, 8)}`,
			name: 'Added later',
			kind: 'tag',
			options: [{ id: `stale-${randomUUID().slice(0, 8)}~a`, value: 'A' }]
		}
	]);
	expect(changed.ok(), await changed.text()).toBeTruthy();

	await importer.getByRole('button', { name: 'Import 1 contact' }).click();
	await expect(importer.getByRole('alert')).toContainText('Attributes changed after this review');
	const after = (await (await call(request, 'loadDataset')).json()) as {
		workers: { name: string }[];
	};
	expect(after.workers.filter((worker) => worker.name === name)).toHaveLength(0);

	// The review stays, read against the new vocabulary; importing again commits.
	await importer.getByRole('button', { name: 'Import 1 contact' }).click();
	await expect(importer.getByRole('status').filter({ hasText: 'Imported' })).toContainText(
		'Imported 1 contact.'
	);
});

test('a text Attribute imports commas, quotes, line breaks and accents, and flags an over-long cell in review', async ({
	page,
	request
}) => {
	const textId = `text-${randomUUID().slice(0, 8)}`;
	const saved = await call(request, 'saveAttributes', [
		{ id: textId, name: 'Nickname', kind: 'text', options: [] }
	]);
	expect(saved.ok(), await saved.text()).toBeTruthy();

	const overLong = 'x'.repeat(201);
	const longest = 'é'.repeat(200);
	const importer = await openImporter(page);
	await importer.getByLabel('CSV file').setInputFiles({
		name: 'text-attribute.csv',
		mimeType: 'text/csv',
		buffer: Buffer.from(
			'Name,Nickname\n' +
				'Worker Alpha,"Café, ""el jefe""\nsegunda línea"\n' +
				`Worker Beta,${overLong}\n` +
				'Worker Gamma,\n' +
				`Worker Delta,${longest}\n`
		)
	});

	// A column whose title matches the text field's name is matched by itself.
	await expect(importer.getByRole('heading', { name: 'Map columns' })).toBeVisible();
	await expect(importer.getByText('2 of 2 columns mapped')).toBeVisible();
	await expect(
		importer.getByRole('group', { name: 'Attributes' }).getByLabel('Nickname', { exact: true })
	).toHaveText('Nickname');

	await importer.getByRole('button', { name: 'Review rows' }).click();
	await expect(importer.getByRole('heading', { name: 'Review' })).toBeVisible();

	const row2 = importer.locator('tr[data-csv-row="2"]');
	await expect(row2).toContainText('Nickname: Café, "el jefe" segunda línea');
	await expect(row2).toContainText('Ready');
	// The longest text wraps, so nothing pushes the status out of the dialog.
	await expect(importer.locator('tr[data-csv-row="5"]')).toContainText(longest);
	const table = importer.locator('[data-slot="table"]');
	expect(
		await table.evaluate((node) => node.scrollWidth - node.parentElement!.clientWidth)
	).toBeLessThanOrEqual(0);

	// An over-long cell goes to review with the 200-character message and is never cut silently.
	const row3 = importer.locator('tr[data-csv-row="3"]');
	await expect(row3).toContainText('Needs a decision');
	await expect(row3).toContainText('Nickname: Longer than 200 characters');
	await expect(importer.getByRole('button', { name: /Import \d+ contacts?/ })).toBeDisabled();

	await row3.getByRole('button', { name: 'Leave out, CSV row 3' }).click();
	await expect(row3).toContainText('Ready, some answers left out');
	await importer.getByRole('button', { name: 'Import 4 contacts' }).click();
	await expect(importer.getByRole('status').filter({ hasText: 'Imported' })).toContainText(
		'Imported 4 contacts.'
	);

	const { body: dataset } = await callInPage<{
		workers: { name: string; attributes: Record<string, string> }[];
	}>(page, 'loadDataset');
	const stored = Object.fromEntries(
		dataset.workers.map((worker) => [worker.name, worker.attributes[textId]])
	);
	expect(stored).toEqual({
		'Worker Alpha': 'Café, "el jefe" segunda línea',
		'Worker Beta': '',
		'Worker Gamma': '',
		'Worker Delta': longest
	});
});
