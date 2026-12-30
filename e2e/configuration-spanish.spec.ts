import { expect, test } from './fixtures.ts';
import { holdRootAppearance } from './appearance.ts';
import { appReady } from './page-ready.ts';
import { addAttributeForm, workerColumn } from './configuration-outline.ts';

test.use({ locale: 'es-MX' });

/**
 * Configuration in Latin American Spanish: the framing, the Attribute editor and a
 * user-entered Worksite name that must stay exactly as typed.
 */

test('shows Spanish Configuration controls and keeps an entered Worksite name verbatim', async ({
	page,
	activeWorksite
}) => {
	await page.goto('/configuration');
	await appReady(page);

	await expect(page.getByRole('heading', { name: 'Configuración', level: 1 })).toBeVisible();
	await expect(page.getByRole('heading', { name: 'Atributos', exact: true })).toBeVisible();
	await expect(page.getByRole('heading', { name: 'Sobre cada Asignación de trabajo' })).toHaveCount(
		0
	);
	await expect(page.getByTestId('assignment-column')).toHaveCount(0);
	await expect(
		workerColumn(page).getByRole('heading', { name: 'Atributos', exact: true })
	).toBeVisible();
	const firstToggle = page
		.getByTestId('attribute-row')
		.first()
		.getByRole('button', { name: /^Mostrar u ocultar valores de/ });
	// The first Attribute is already selected on a wide layout, so only open it when needed.
	if ((await firstToggle.getAttribute('aria-expanded')) !== 'true') await firstToggle.click();
	await expect(firstToggle).toHaveAttribute('aria-expanded', 'true');
	await expect(workerColumn(page).getByTestId('abbreviation-header')).toHaveText('Forma corta');
	await expect(page.getByRole('heading', { name: 'Asuntos laborales', exact: true })).toBeVisible();
	await expect(page.getByRole('heading', { name: 'Idiomas', exact: true })).toBeVisible();
	await expect(page.getByRole('heading', { name: 'Zona de peligro', exact: true })).toBeVisible();
	const dangerZone = page.getByRole('region', { name: 'Zona de peligro' });
	await expect(dangerZone).toContainText('Idiomas');
	await expect(dangerZone).toContainText('Vistas guardadas');
	await expect(page.getByLabel('Trabajadores por Líder')).toHaveValue('5');
	await expect(page.getByTestId('worksite-card').getByText('Un Líder por cada')).toBeVisible();
	await expect(
		page.getByTestId('worksite-card').getByText('trabajadores', { exact: true })
	).toBeVisible();

	const name = `Cocina Central ${Date.now()}`;
	// The accessible name carries the visible Worksite name (WCAG 2.5.3).
	await page
		.getByRole('button', { name: `Editar nombre del lugar de trabajo: ${activeWorksite.name}` })
		.click();
	const input = page.getByRole('textbox', { name: 'Nombre del lugar de trabajo' });
	await input.fill(name);
	await input.press('Enter');

	await page.getByRole('button', { name: 'Guardar todo' }).click();
	await expect(page.getByRole('button', { name: 'Guardar todo' })).toHaveCount(0);

	await page.reload();
	await appReady(page);
	await expect(
		page.getByRole('button', { name: `Editar nombre del lugar de trabajo: ${name}` })
	).toContainText(name);
});

test('edits an Attribute through Spanish labels and validation', async ({ page }) => {
	await page.goto('/configuration');
	await appReady(page);

	await workerColumn(page).getByTestId('add-attribute').click();
	const form = addAttributeForm(workerColumn(page));
	await expect(
		page.getByText('Selecciona Guardar todo después de agregar el atributo')
	).toBeVisible();
	await expect(
		form.getByRole('combobox', { name: /Tipo de atributo: Selección única/ })
	).toBeVisible();
	await expect(form.getByRole('combobox', { name: /Alcance:/ })).toHaveCount(0);
	await expect(
		page.getByText(
			'Define áreas de trabajo, roles y cualquier otro elemento que categorice a las personas en tu lugar de trabajo.'
		)
	).toBeVisible();

	// An empty name is rejected with the Spanish inline error.
	await form.getByRole('button', { name: 'Agregar atributo', exact: true }).click();
	await expect(page.getByText('Ingresa un nombre de atributo.')).toBeVisible();

	await page.getByLabel('Nombre visible').fill('Turno');
	await form.getByRole('button', { name: 'Agregar atributo', exact: true }).click();
	await expect(
		page.getByRole('button', { name: 'Mostrar u ocultar valores de Turno' })
	).toBeVisible();

	await page.getByRole('button', { name: 'Descartar' }).click();
	await expect(
		page.getByRole('button', { name: 'Mostrar u ocultar valores de Turno' })
	).toHaveCount(0);
});

test('wraps Sync heading and sticky Attributes header cleanly at 400x800 125% and 150%', async ({
	page
}) => {
	await page.setViewportSize({ width: 400, height: 800 });
	await page.goto('/configuration');
	await appReady(page);

	const viewport = page.getByTestId('tab-scroll-viewport');
	const workerCol = workerColumn(page);
	const outlineHead = workerCol.locator('[data-outline-head]');
	const syncWell = page.getByTestId('sync-well');

	for (const profile of [
		{ density: 'comfortable' as const, textSize: '125' as const },
		{ density: 'standard' as const, textSize: '150' as const }
	]) {
		await holdRootAppearance(page, { ...profile, motion: 'reduce' });
		await expect(syncWell).toBeVisible();
		await expect(outlineHead).toBeVisible();

		// Wait for ResizeObserver to publish the wrapped --outline-head height.
		await expect
			.poll(async () =>
				workerCol.evaluate((card) => {
					const head = card.querySelector<HTMLElement>('[data-outline-head]');
					const published = parseFloat(card.style.getPropertyValue('--outline-head') || '0');
					return head ? Math.abs(published - head.offsetHeight) : 999;
				})
			)
			.toBeLessThanOrEqual(1);

		const overflow = await viewport.evaluate((node) => ({
			viewportExcess: node.scrollWidth - node.clientWidth,
			documentExcess: document.documentElement.scrollWidth - document.documentElement.clientWidth
		}));
		expect(
			overflow.viewportExcess,
			`${profile.density} ${profile.textSize} viewport`
		).toBeLessThanOrEqual(1);
		expect(
			overflow.documentExcess,
			`${profile.density} ${profile.textSize} document`
		).toBeLessThanOrEqual(1);

		const vpBox = (await viewport.boundingBox())!;
		const headBox = (await outlineHead.boundingBox())!;
		const syncBox = (await syncWell.boundingBox())!;
		expect(headBox.x + headBox.width).toBeLessThanOrEqual(vpBox.x + vpBox.width + 1);
		expect(syncBox.x + syncBox.width).toBeLessThanOrEqual(vpBox.x + vpBox.width + 1);
	}

	// Resizing up to desktop and back keeps --outline-head synchronized with zero horizontal overflow.
	await page.setViewportSize({ width: 1440, height: 900 });
	await expect
		.poll(async () =>
			workerCol.evaluate((card) => {
				const head = card.querySelector<HTMLElement>('[data-outline-head]');
				const published = parseFloat(card.style.getPropertyValue('--outline-head') || '0');
				return head ? Math.abs(published - head.offsetHeight) : 999;
			})
		)
		.toBeLessThanOrEqual(1);
	await page.setViewportSize({ width: 400, height: 800 });
	await expect
		.poll(async () => viewport.evaluate((node) => node.scrollWidth - node.clientWidth))
		.toBeLessThanOrEqual(1);
});
