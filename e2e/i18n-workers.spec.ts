import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { openWorkersTable, seedInspectorWorkers } from './workers-table-page.ts';
import { call, offCall, onCall } from './calls.ts';
import { holdRootAppearance } from './appearance.ts';

/**
 * The Workers view in Latin American Spanish: table and record reading, contact
 * and Assessment editing, Notes, Relationships, Agitations, filters and bulk
 * actions, Contact import, and draft recovery. User content (names, Attribute
 * labels, Languages, Agitations) stays exactly as entered.
 */
test.use({ locale: 'es-MX', viewport: { width: 1440, height: 900 } });

/** The editor popover of a field, wherever it opens. */
const editor = (page: Page) => page.locator('[data-overlay-kind="popover"]');
/** Email and Phone edit in place inside the panel (or sheet), not in a popover. */
const inlineField = (page: Page) => page.getByTestId('record-panel');

const rows = (page: Page) => page.locator('tbody tr[data-worker-id]');

/** The row for one Worker, by the name it keeps verbatim. */
const row = (page: Page, name: string) => page.getByRole('row', { name: new RegExp(name) });

/** Selects a Worker the way an organizer does: a click on the name cell. */
async function selectWorker(page: Page, name: string) {
	await row(page, name).locator('td').nth(1).click();
	await expect(
		page.getByRole('complementary', { name: `Detalles del trabajador: ${name}` })
	).toBeVisible();
}

/** The stored Assessment of a Worker, read through the same API the app uses. */
async function storedAssessment(request: APIRequestContext, name: string): Promise<string> {
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: { name: string; assessment: string; email: string; notes: { text: string }[] }[];
	};
	return body.workers.find((worker) => worker.name === name)?.assessment ?? '';
}

async function storedWorker(request: APIRequestContext, name: string) {
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: {
			name: string;
			email: string;
			notes: { text: string }[];
			agitations: string[];
			relationships: string[];
		}[];
	};
	return body.workers.find((worker) => worker.name === name);
}

test('the table and record read in Spanish while names and Worksite vocabulary stay verbatim', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request, { seed: seedInspectorWorkers, rows: 3 });

	// The shared route title is Spanish; the table brings its own translated headings.
	await expect(page.getByRole('heading', { name: 'Trabajadores', level: 1 })).toBeVisible();
	const headers = (await page.getByRole('columnheader').allTextContents()).map((text) =>
		text.trim()
	);
	expect(headers).toEqual(['', 'Nombre', 'Evaluación', 'Idiomas', 'Department', 'Shifts']);
	await expect(page.getByRole('searchbox', { name: 'Buscar nombre' })).toBeVisible();
	await expect(page.getByTestId('worker-count')).toHaveText('3 trabajadores');
	await expect(page.getByRole('button', { name: 'Nuevo trabajador' })).toBeVisible();

	// User content is untouched: names, Attribute labels and Languages keep their text.
	await expect(row(page, 'Ada Lovelace').locator('[data-name-cell]')).toHaveText('Ada Lovelace');
	await expect(page.getByRole('columnheader', { name: 'Department' })).toBeVisible();
	await expect(row(page, 'Ada Lovelace').getByText('English')).toBeVisible();

	await selectWorker(page, 'Ada Lovelace');
	const ada = page.getByRole('complementary', { name: 'Detalles del trabajador: Ada Lovelace' });
	await expect(ada.locator('h3')).toHaveText([
		'Notas',
		'Asuntos laborales',
		'Relaciones',
		'Atributos',
		'Idiomas'
	]);
	// Contact sits in the header as a named group; its terms are read by a screen reader.
	const contact = ada.getByRole('group', { name: 'Contacto' });
	await expect(contact).toBeVisible();
	await expect(contact.locator('dt')).toHaveText(['Correo electrónico', 'Teléfono']);

	// Assessment labels come from the one shared mapping: individual in the picker,
	// with Sin evaluar distinct from the five-level scale.
	await ada.getByRole('button', { name: 'Editar evaluación para Ada Lovelace' }).click();
	const menu = page.getByRole('menu');
	await expect(menu.getByRole('menuitemradio', { name: 'Líder' })).toBeVisible();
	await expect(menu.getByRole('menuitemradio', { name: 'Sin evaluar' })).toBeVisible();
	await menu.getByRole('menuitemradio', { name: 'Líder' }).click();
	await expect(page.getByTestId('status-line')).toContainText(
		'Se guardó Evaluación de Ada Lovelace'
	);
	expect(await storedAssessment(request, 'Ada Lovelace')).toBe('Leader');

	// A contact edit saves under its Spanish label, and the canonical value is stored.
	await ada.getByRole('button', { name: 'Editar correo electrónico' }).click();
	await inlineField(page)
		.getByLabel('Correo electrónico', { exact: true })
		.fill('ada.es@example.test');
	await inlineField(page).getByLabel('Correo electrónico', { exact: true }).press('Enter');
	await expect(page.getByTestId('status-line')).toContainText(
		'Se guardó Correo electrónico de Ada Lovelace'
	);
	expect((await storedWorker(request, 'Ada Lovelace'))?.email).toBe('ada.es@example.test');

	// A refused contact write stays open with Spanish copy and keeps the typed value.
	await onCall(page, 'editWorker', (route) => route.abort());
	await ada.getByRole('button', { name: 'Editar correo electrónico' }).click();
	await inlineField(page).getByLabel('Correo electrónico', { exact: true }).fill('not-an-email');
	await inlineField(page).getByLabel('Correo electrónico', { exact: true }).press('Enter');
	await expect(inlineField(page).getByRole('alert')).toBeVisible();
	await expect(inlineField(page).getByLabel('Correo electrónico', { exact: true })).toHaveValue(
		'not-an-email'
	);
	await offCall(page, 'editWorker');
});

test('Notes, Relationships and Agitations are edited in Spanish', async ({ page, request }) => {
	await openWorkersTable(page, request, { seed: seedInspectorWorkers, rows: 3 });
	await selectWorker(page, 'Ada Lovelace');
	const ada = page.getByRole('complementary', { name: 'Detalles del trabajador: Ada Lovelace' });

	// A Note written in Spanish saves and reads back unchanged.
	await ada.getByRole('textbox', { name: 'Nota' }).fill('Hablé con Ada sobre el turno de noche.');
	await ada.getByRole('textbox', { name: 'Nota' }).press('ControlOrMeta+Enter');
	await expect(ada).toContainText('Hablé con Ada sobre el turno de noche.');
	await expect(page.getByTestId('status-line')).toContainText(
		'Se agregó una nota para Ada Lovelace'
	);

	// A Relationship is found through Spanish controls and reports in Spanish.
	await ada.getByRole('button', { name: 'Agregar relación' }).click();
	await editor(page)
		.getByRole('searchbox', { name: 'Buscar trabajadores para relacionar' })
		.fill('grace');
	const list = editor(page).getByRole('list', {
		name: 'Trabajadores con quienes puedes relacionar'
	});
	await list.getByRole('button', { name: 'Grace Hopper, Simpatizante' }).click();
	await expect(page.getByTestId('status-line')).toContainText(
		'Se agregó una relación entre Ada Lovelace y Grace Hopper'
	);
	const grace = await storedWorker(request, 'Grace Hopper');
	const adaStored = await storedWorker(request, 'Ada Lovelace');
	expect(adaStored?.relationships.length).toBe(1);
	expect(grace?.relationships.length).toBe(1);

	// The Agitation section keeps its provisional Spanish term and user text verbatim.
	await expect(ada.getByRole('heading', { name: 'Asuntos laborales' })).toBeVisible();
	await ada.getByRole('button', { name: 'Quitar el asunto laboral Pay' }).click();
	await expect(page.getByTestId('status-line')).toContainText(
		'Se quitó un asunto laboral de Ada Lovelace'
	);
	await ada.getByRole('button', { name: 'Agregar asunto laboral' }).click();
	await editor(page).getByRole('searchbox', { name: 'Asunto laboral' }).fill('Domingos libres');
	await editor(page)
		.getByRole('button', { name: 'Agregar "Domingos libres" como nuevo asunto laboral' })
		.click();
	await expect(page.getByTestId('status-line')).toContainText(
		'Se agregó un asunto laboral para Ada Lovelace'
	);
	const stored = await storedWorker(request, 'Ada Lovelace');
	expect(stored?.agitations.length).toBe(1);
});

test('filters and bulk updates use Spanish, keeping canonical filter values', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request, { rows: 8 });

	// An empty search names what was searched and offers the Spanish clear action.
	const search = page.getByRole('searchbox', { name: 'Buscar nombre' });
	await search.fill('zzz');
	await expect(page.getByText('Ningún trabajador coincide con “zzz”.')).toBeVisible();
	await page.getByRole('button', { name: 'Borrar búsqueda' }).click();
	await expect(rows(page)).toHaveCount(8);

	// A configured-answer filter still keys on the answer id; the labels are translated.
	await page
		.getByRole('columnheader', { name: 'Department' })
		.getByRole('button', {
			name: 'Filtrar Department'
		})
		.click();
	await page.getByRole('menuitemcheckbox', { name: 'Front of House' }).click();
	await expect(rows(page)).toHaveCount(4);
	await page.keyboard.press('Escape');
	await page.getByRole('button', { name: 'Borrar filtros' }).click();

	// Zero, one and many selected Workers each read as a complete Spanish message.
	await page.getByRole('checkbox', { name: 'Seleccionar a Ada Lovelace' }).check();
	await expect(page.getByTestId('worker-count')).toContainText('1 seleccionado');
	await page.getByRole('checkbox', { name: 'Seleccionar a Grace Hopper' }).check();
	await expect(page.getByTestId('worker-count')).toContainText('2 seleccionados');
	await page.getByTestId('bulk-bar').getByRole('button', { name: 'Borrar selección' }).click();
	await expect(page.getByTestId('bulk-bar')).toHaveCount(0);

	// A bulk Assessment change saves the canonical value and reports in Spanish.
	await page.getByRole('checkbox', { name: 'Seleccionar a Ada Lovelace' }).check();
	await page.getByTestId('bulk-bar').getByRole('button', { name: 'Editar', exact: true }).click();
	await page.getByRole('menuitem', { name: 'Establecer evaluación' }).click();
	await page.getByRole('menuitem', { name: 'Líder' }).click();
	await expect(page.getByTestId('status-line')).toContainText(
		'Se guardó Evaluación para 1 trabajador'
	);
	expect(await storedAssessment(request, 'Ada Lovelace')).toBe('Leader');

	// An Assessment filter shows the translated label but filters by the canonical value.
	await page
		.getByRole('columnheader', { name: 'Evaluación' })
		.getByRole('button', {
			name: 'Filtrar Evaluación'
		})
		.click();
	await page.getByRole('menuitemcheckbox', { name: 'Líder' }).click();
	await expect(rows(page)).toHaveCount(1);
	await page.keyboard.press('Escape');
	await page.getByRole('button', { name: 'Borrar filtros' }).click();
	await expect(rows(page)).toHaveCount(8);

	// A refused batch keeps its Spanish failure text.
	await onCall(page, 'changeWorkers', (route) => route.abort());
	await page.getByRole('checkbox', { name: 'Seleccionar a Grace Hopper' }).check();
	await page.getByTestId('bulk-bar').getByRole('button', { name: 'Editar', exact: true }).click();
	await page.getByRole('menuitem', { name: 'Establecer evaluación' }).click();
	await page.getByRole('menuitem', { name: 'Activista' }).click();
	await expect(page.getByTestId('status-line')).toContainText(
		'No se pudo establecer la evaluación para 2 trabajadores.'
	);
	await expect(page.getByTestId('status-line').getByRole('alert')).toContainText(
		'No se guardó nada.'
	);
	await offCall(page, 'changeWorkers');
});

test('Contact import explains unusable phones and skipped rows in Spanish', async ({
	page,
	request
}) => {
	await page.goto('/workers');
	await appReady(page);
	await page.getByRole('button', { name: 'Importar contactos' }).click();

	const importer = page.getByRole('dialog', { name: 'Importar contactos desde CSV' });
	await expect(importer).toBeVisible();
	await importer.getByLabel('Archivo CSV').setInputFiles({
		name: 'contactos.csv',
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

	await expect(importer.getByRole('heading', { name: 'Asignar columnas' })).toBeVisible();
	await importer.getByRole('button', { name: 'Revisar filas' }).click();
	await expect(importer.getByRole('heading', { name: 'Revisar' })).toBeVisible();

	await expect(importer.getByText('No es un número de 10 dígitos', { exact: true })).toHaveCount(2);
	await expect(importer.getByText('Lista, teléfono en blanco')).toHaveCount(2);
	await expect(importer.getByText('Lista', { exact: true })).toHaveCount(4);

	// The summary counts every row.
	const summary = importer.getByRole('status');
	await expect(summary).toContainText(
		'2 filas tienen un teléfono que no es un número de 10 dígitos'
	);
	await expect(summary).toContainText('filas 6 y 7 del CSV');

	// A missing Name is skipped, and the completion counts the phones left blank.
	await expect(importer.getByRole('button', { name: 'Importar 6 contactos' })).toBeEnabled();
	await importer.getByRole('button', { name: 'Importar 6 contactos' }).click();
	const completed = importer.getByRole('status').filter({ hasText: 'Se importaron' });
	await expect(completed).toContainText('Se importaron 6 contactos.');
	await expect(completed).toContainText('2 números de teléfono quedaron en blanco.');

	// The preview's promise is what the core stores.
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: { name: string; phone: string }[];
	};
	const stored = Object.fromEntries(body.workers.map((worker) => [worker.name, worker.phone]));
	expect(stored['Ada Lovelace']).toBe('(555) 010-0100');
	expect(stored['Mary Jackson']).toBe('');
	expect(stored['Annie Easley']).toBe('');
});

test('a restored draft banner reads in Spanish and Discard them forgets it', async ({
	page,
	request
}) => {
	const created = await call(request, 'importWorkers', [
		{ name: 'Borrador Keeper' },
		{ name: 'Otra Persona' }
	]);
	expect(created.ok()).toBeTruthy();
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: { id: string; name: string }[];
	};
	const keeper = body.workers.find((worker) => worker.name === 'Borrador Keeper');
	expect(keeper).toBeTruthy();

	await page.goto('/workers');
	await appReady(page);
	await selectWorker(page, 'Borrador Keeper');
	const panel = page.getByRole('complementary', {
		name: 'Detalles del trabajador: Borrador Keeper'
	});
	await panel.getByRole('button', { name: 'Editar correo electrónico' }).click();
	await inlineField(page)
		.getByLabel('Correo electrónico', { exact: true })
		.fill('borrador@example.test');

	// The autosave lands about a second after the last keystroke.
	await expect
		.poll(async () => {
			const draft = (await (
				await call(request, 'readDraft', undefined, { id: keeper!.id })
			).json()) as {
				draft: unknown;
			};
			return draft.draft;
		})
		.not.toBeNull();

	await page.reload();
	await appReady(page);
	await selectWorker(page, 'Borrador Keeper');
	const restored = page.getByTestId('restored-draft');
	await expect(restored).toContainText('Se restauraron cambios sin guardar de');
	await panel.getByRole('button', { name: 'Descartarlos' }).click();
	await expect(restored).toHaveCount(0);
	await expect(panel.getByRole('textbox', { name: 'Correo electrónico' })).toHaveCount(0);
});

test('adding the first Worker confirms their name in Spanish', async ({ page }) => {
	await page.goto('/overview');
	await appReady(page);
	await page.getByRole('link', { name: 'Agregar primer trabajador' }).click();
	const name = page.getByPlaceholder('Agregar nombre');
	await expect(name).toBeFocused();
	await name.fill('María Díaz');
	await name.press('Enter');
	await expect(page.getByTestId('status-line')).toContainText('Se agregó a María Díaz');
});

test('the Spanish toolbar avoids clipping at 1024x640 150% and count overlap at 400x800', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request, { seed: seedInspectorWorkers, rows: 3 });

	const boxesOverlap = (
		a: { x: number; y: number; width: number; height: number },
		b: { x: number; y: number; width: number; height: number }
	) =>
		a.x < b.x + b.width - 0.5 &&
		a.x + a.width > b.x + 0.5 &&
		a.y < b.y + b.height - 0.5 &&
		a.y + a.height > b.y + 0.5;

	const toolbar = page.getByTestId('workers-toolbar');
	const count = page.getByTestId('worker-count');
	const newWorker = toolbar.locator('[data-new-worker-trigger]');

	await page.getByRole('button', { name: 'Filtrar Department' }).click();
	await page.getByRole('menuitemcheckbox', { name: 'Front of House' }).click();
	await page.keyboard.press('Escape');
	await expect(page.getByTestId('active-condition')).toBeVisible();

	// Desktop 1024x640 Spanish 150%: Nuevo trabajador wraps inside the table shell with zero clip.
	await page.setViewportSize({ width: 1024, height: 640 });
	await holdRootAppearance(page, { density: 'standard', textSize: '150', motion: 'reduce' });
	await expect(newWorker).toBeVisible();
	const cardRight = await toolbar.evaluate((node) => {
		const card = node.closest('.overflow-hidden') ?? node;
		return card.getBoundingClientRect().right;
	});
	const newWorkerBox = (await newWorker.boundingBox())!;
	expect(newWorkerBox.x + newWorkerBox.width).toBeLessThanOrEqual(cardRight + 1);
	await newWorker.click({ trial: true });

	// The sticky header must leave room to open a worker with the filter chip present.
	await row(page, 'Ada Lovelace').locator('[data-pin="name"]').click({ trial: true });
	await page.getByRole('button', { name: 'Borrar filtros' }).click();

	// Phone 400x800 in Comfortable 125% and Standard 150%: count never overlaps Filters or New Worker.
	for (const profile of [
		{ density: 'comfortable' as const, textSize: '125' as const },
		{ density: 'standard' as const, textSize: '150' as const }
	]) {
		await page.setViewportSize({ width: 400, height: 800 });
		await holdRootAppearance(page, { ...profile, motion: 'reduce' });

		const filters = toolbar.getByRole('button', { name: /^Filtros/ });
		await expect(count).toBeVisible();
		await expect(filters).toBeVisible();
		await expect(newWorker).toBeVisible();

		const toolbarBox = (await toolbar.boundingBox())!;
		const countBox = (await count.boundingBox())!;
		const filtersBox = (await filters.boundingBox())!;
		const phoneNewWorkerBox = (await newWorker.boundingBox())!;

		expect(boxesOverlap(countBox, filtersBox), `${profile.density} ${profile.textSize}`).toBe(
			false
		);
		expect(
			boxesOverlap(countBox, phoneNewWorkerBox),
			`${profile.density} ${profile.textSize}`
		).toBe(false);
		expect(phoneNewWorkerBox.x + phoneNewWorkerBox.width).toBeLessThanOrEqual(
			toolbarBox.x + toolbarBox.width + 1
		);
		await filters.click({ trial: true });
		await newWorker.click({ trial: true });

		// Bulk-selection mode stays clear of the selected count and inside the toolbar.
		await page.getByRole('checkbox', { name: 'Seleccionar a Ada Lovelace' }).check();
		const bulkBar = page.getByTestId('bulk-bar');
		await expect(bulkBar).toBeVisible();
		const selectedCountBox = (await count.boundingBox())!;
		const bulkBox = (await bulkBar.boundingBox())!;
		expect(boxesOverlap(selectedCountBox, bulkBox)).toBe(false);
		expect(bulkBox.x + bulkBox.width).toBeLessThanOrEqual(toolbarBox.x + toolbarBox.width + 1);
		await bulkBar.getByRole('button', { name: 'Borrar selección' }).click();
		await expect(bulkBar).toHaveCount(0);
	}
});
