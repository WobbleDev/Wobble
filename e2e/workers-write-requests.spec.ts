import { expect, test } from './fixtures.ts';
import { ownedShim } from './owned-shim.ts';
import { appReady } from './page-ready.ts';
import { seedWorkers } from './workers-table-grid.ts';
import { openWorkersTable } from './workers-table-page.ts';
import { call, isCall, isCoreRequest, nameOf } from './calls.ts';

test('editing an Assessment reloads the dataset once', async ({ page, request }) => {
	await openWorkersTable(page, request, { rows: 8 });

	let datasetRequests = 0;
	page.on('request', (sent) => {
		if (isCall(sent, 'loadDataset')) datasetRequests += 1;
	});

	const ada = page.locator('tbody tr[data-worker-id]').filter({ hasText: 'Ada Lovelace' });
	const assessment = ada.locator('td').nth(2);
	await assessment.click();
	await expect(page.getByRole('menu')).toBeVisible();
	await page.getByRole('menuitemradio', { name: 'Leader' }).click();
	await expect(assessment).toHaveText('Leader');
	await expect.poll(() => datasetRequests).toBe(1);
});

test('saving an Email or a Phone sends the save, one dataset read and one status check', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request, { rows: 8 });
	await page
		.getByRole('gridcell', { name: 'Name for Ada Lovelace: Ada Lovelace', exact: true })
		.click();
	const panel = page.getByTestId('record-panel');
	await expect(panel.getByRole('button', { name: 'Edit email' })).toBeVisible();

	let sent: string[] = [];
	page.on('request', (made) => {
		const name = nameOf(made);
		// The panel reads its draft and the settings on its own clock; a save asks for neither.
		if (isCoreRequest(made) && !/(Draft|Settings)$/.test(name)) sent.push(name);
	});

	for (const [button, label, value] of [
		['Edit email', 'Email', 'ada.king@example.test'],
		['Edit phone', 'Phone', '5550100100']
	]) {
		sent = [];
		await panel.getByRole('button', { name: button }).click();
		await panel.getByLabel(label, { exact: true }).fill(value);
		await panel.getByLabel(label, { exact: true }).press('Enter');
		await expect(page.getByTestId('status-line')).toContainText(`Saved Ada Lovelace's ${label}`);
		await expect.poll(() => [...sent].sort()).toEqual(['bootStatus', 'editWorker', 'loadDataset']);
	}
});

test('an inline Attribute edit and a bulk Attribute edit each reload the dataset once', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request, { rows: 8 });
	const dataset = (await (await call(request, 'loadDataset')).json()) as {
		attributes: { id: string; name: string }[];
	};
	const department = dataset.attributes.find((attribute) => attribute.name === 'Department')!.id;

	let datasetRequests = 0;
	page.on('request', (sent) => {
		if (isCall(sent, 'loadDataset')) datasetRequests += 1;
	});

	const ada = page.locator('tbody tr[data-worker-id]').filter({ hasText: 'Ada Lovelace' });
	const cell = ada.locator(`td[data-column-id="${department}"]`);
	await cell.click();
	await page.getByRole('menuitemradio', { name: 'Middle of House' }).click();
	await expect(cell).toContainText('Middle of House');
	await expect.poll(() => datasetRequests).toBe(1);

	// A batch writes one call per Worker, and still reloads the dataset once.
	datasetRequests = 0;
	await page.getByRole('checkbox', { name: 'Select Ada Lovelace' }).check();
	await page.getByRole('checkbox', { name: 'Select Grace Hopper' }).check();
	await page.getByTestId('bulk-bar').getByRole('button', { name: 'Edit', exact: true }).click();
	await page.getByRole('menuitem', { name: 'Set Department' }).click();
	await page.getByRole('menuitemradio', { name: 'Front of House' }).click();
	await page.getByRole('button', { name: 'Apply', exact: true }).click();
	await expect(page.getByText('Saved Department for 2 workers')).toBeVisible();
	await expect.poll(() => datasetRequests).toBe(1);
});

test('an edit still saves when the remembered Worksite id is gone from the database', async ({
	page,
	playwright
}) => {
	// Reads with a gone id fall back to the installation's first Worksite. On the suite's server
	// that is whichever one the run made first, maybe with no Workers, so this test runs its own.
	const app = await ownedShim(playwright.request);
	try {
		await app.start();
		await app.createWorksite();
		await seedWorkers(app.request);
		// A database swapped under the app, or a Worksite deleted elsewhere, leaves this id behind.
		// Reads fall back to the first Worksite, so the page looks healthy while writes were refused.
		// The fixture names a real Worksite on every request; drop that so the page's own memory is
		// what is sent.
		await page.context().setExtraHTTPHeaders({});
		// The fixture's init script stores its own id; this one runs after it.
		await page.addInitScript(() =>
			localStorage.setItem('wobble.active-worksite-id', 'worksite-gone')
		);
		await page.goto(`${app.url}/workers`);
		await appReady(page);

		const ada = page.locator('tbody tr[data-worker-id]').filter({ hasText: 'Ada Lovelace' });
		const assessment = ada.locator('td').nth(2);
		await assessment.click();
		const other = page.getByRole('menuitemradio', { checked: false }).first();
		const name = (await other.textContent())?.trim() ?? '';
		await other.click();
		await expect(assessment).toHaveText(name);
		await expect(page.getByText(/Could not save/)).toHaveCount(0);
	} finally {
		await app.dispose();
	}
});
