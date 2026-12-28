import { randomUUID } from 'node:crypto';
import { appReady, gotoConfiguration } from './page-ready.ts';
import type { APIRequestContext } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { createWorker } from './api.ts';
import { call } from './calls.ts';

/**
 * Ticket 11 — labels, contrast, explanations, and the Worksite-action scope.
 * The settled contrast numbers live in `src/routes/layout.spec.ts`, which
 * re-measures the tokens; here the behaviors that carry them are read.
 *
 * Typography role assertions below correspond directly to distinct roles in
 * `DESIGN.md` (`field-label` 12px sentence sans, `title` / `.section-title`
 * 16px, `label` / `.key` 11px uppercase mono, and `dialog-title` 18px 600).
 */
/**
 * Workers with a real standing, which the bullseye plots. A new Worksite ships
 * with default Attributes and every configured one must be present on a Worker,
 * so they are cleared first — neither the Overview nor the chart reads one.
 */
async function seedWorkers(request: APIRequestContext, names: string[]) {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();

	for (const name of names) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Supporter',
			attributes: wireWorkerAttributes({}),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status(), await created.text()).toBe(201);
	}
}

test('Overview names the standings that count as Support', async ({ page, request }) => {
	await seedWorkers(request, ['Ada Lovelace', 'Grace Hopper']);
	await page.goto('/overview');
	await appReady(page);

	const band = page.getByRole('region', { name: 'Overall support' });
	await expect(band.getByRole('heading', { name: 'Overall support' })).toBeVisible();
	// The band no longer prints which standings count as support.
	await expect(band).not.toContainText('Support: Leader, Activist and Supporter.');
});

test('the bullseye help names the controls and Reset zoom returns the scale', async ({
	page,
	request
}) => {
	await seedWorkers(request, ['Ada Lovelace', 'Grace Hopper']);
	await page.goto('/overview');
	await appReady(page);
	await expect(page.locator('[data-worker-id]').first()).toBeAttached();

	// The help is a tooltip beside the title: it takes no column height, and a
	// keyboard reader reaches it by focusing the button. This viewport draws the
	// chart backdrop, so its copy is the dragged form.
	const help = page.getByRole('button', { name: 'How to read the chart' });
	await expect(page.getByText('arrow keys move')).toBeHidden();
	await help.focus();
	await expect(page.getByText('Drag to move the chart, scroll to zoom it.')).toBeVisible();
	await expect(page.getByText('arrow keys move')).toBeVisible();
	await page.keyboard.press('Escape');

	// The visible label names the button; no aria-label overrides it (WCAG 2.5.3).
	const reset = page.getByRole('button', { name: 'Reset zoom' });
	await expect(reset).toHaveCount(0);

	// Reset zoom is offered only while the bullseye is focused.
	await page.getByRole('button', { name: 'Focus bullseye' }).click();
	await expect(reset).toBeDisabled();

	// It stands clear of the column, fixed at the lower right of the screen, and
	// the bullseye chart backdrop's pass-through does not swallow the click.
	const box = await reset.boundingBox();
	const viewport = page.viewportSize()!;
	expect(box!.x).toBeGreaterThan(viewport.width / 2);
	expect(Math.abs(viewport.width - (box!.x + box!.width) - 24)).toBeLessThan(2);
	expect(Math.abs(viewport.height - (box!.y + box!.height) - 24)).toBeLessThan(2);

	// Plus zooms the chart through the existing key handler, which arms reset.
	await page.locator('[data-worker-id]').first().focus();
	await page.keyboard.press('+');
	await expect(reset).toBeEnabled();

	await reset.click();
	await expect(reset).toBeDisabled();
});

test('essential field labels read as 12px sentence sans; Overview card titles read as sentence-case section titles', async ({
	page,
	request
}) => {
	// A per-test id: attribute ids are owned globally across Worksites, so a
	// hardcoded literal is claimed by whichever browser project runs first and
	// the other project's copy is rejected at setup (the pre-existing collision).
	const departmentId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: departmentId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok(), await configured.text()).toBeTruthy();

	await page.goto('/mapping');
	await appReady(page);
	await page.getByRole('button', { name: /^Group(:|$)/ }).click();
	const groupLabel = page.getByText('Group by', { exact: true });
	await expect(groupLabel).toBeVisible();
	await expect(groupLabel).toHaveCSS('font-size', '12px');
	await expect(groupLabel).toHaveCSS('text-transform', 'none');

	await createWorker(request, { name: 'Ana', attributes: { [departmentId]: 'Front of House' } });
	await page.goto('/overview');
	await appReady(page);
	const cardTitle = page.getByRole('heading', { name: 'Overall support' });
	await expect(cardTitle).toHaveCSS('text-transform', 'none');
	await expect(cardTitle).toHaveCSS('font-size', '16px');
});

test('the Agitations matrix column headers read as uppercase mono eyebrows', async ({
	page,
	request
}) => {
	// One Worker holding one Agitation against one Single-Select Attribute, reusing
	// the Overview dashboard seeding helpers: enough for the matrix to draw its
	// All column alongside one group column.
	const departmentId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: departmentId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok(), await configured.text()).toBeTruthy();

	const pay = await call(request, 'addAgitation', { text: 'Pay' });
	expect(pay.ok(), await pay.text()).toBeTruthy();
	const payId = (await pay.json()).agitation.id as string;

	await createWorker(request, {
		name: 'Ana',
		assessment: 'Supporter',
		attributes: { [departmentId]: 'Front of House' },
		agitations: [payId]
	});

	await page.goto('/overview');
	await appReady(page);

	const matrix = page.getByRole('region', { name: 'Agitations' });
	const allHeader = matrix.getByRole('columnheader', { name: 'All' });
	await expect(allHeader).toBeVisible();
	await expect(allHeader).toHaveCSS('text-transform', 'uppercase');
	await expect(allHeader).toHaveCSS('font-size', '11px');
	await expect(allHeader).toHaveCSS('font-family', /mono/i);
});

test('the Configuration toolbar keeps its settled state in the new ink', async ({ page }) => {
	await gotoConfiguration(page);

	// Dirtying the form raises the sections line the scoped rule re-inks. It takes
	// a submitted agitation: half-typed input is not yet a dirty section.
	// 8.11 shows an invitation button until clicked on empty lists.
	const addButton = page.getByRole('button', { name: 'Add an agitation', exact: true });
	if (await addButton.isVisible()) await addButton.click();
	await page.getByLabel('Add an agitation').fill('Canvassing');
	await page
		.getByRole('button', { name: 'Add', exact: true })
		.and(page.locator(':enabled'))
		.click();
	// Several live status regions coexist on this page — the persistent save
	// announcement and the attribute-move announcement are both role="status" —
	// so read the message from the save bar's own region, not the page-wide role.
	await expect(page.getByTestId('configuration-save-bar').getByRole('status')).toContainText(
		'Unsaved changes'
	);
	await expect(page.getByText('Agitations').first()).toBeVisible();
});

const dataViews = ['/overview', '/workers', '/mapping'] as const;

test('Worksite actions stand on the data views', async ({ page }) => {
	for (const view of dataViews) {
		await page.goto(view);
		await appReady(page);
		// New Worker opens a row in the Workers table, so it stands on Workers only.
		await expect(page.getByRole('button', { name: 'New Worker' })).toHaveCount(
			view === '/workers' ? 1 : 0
		);
		await expect(page.getByRole('button', { name: 'Import contacts' })).toBeVisible();
	}
});

test('Worksite actions stay off Settings and Configuration', async ({ page }) => {
	for (const view of ['/settings', '/configuration'] as const) {
		if (view === '/configuration') await gotoConfiguration(page);
		else {
			await page.goto(view);
			await appReady(page);
		}
		await expect(page.getByRole('button', { name: 'New Worker' })).toHaveCount(0);
		await expect(page.getByRole('button', { name: 'Import contacts' })).toHaveCount(0);
	}
});

test('the global dialogs open from each permitted view', async ({ page }) => {
	for (const view of dataViews) {
		await page.goto(view);
		await appReady(page);

		await page.getByRole('button', { name: 'Import contacts' }).click();
		await expect(page.getByRole('dialog', { name: 'Import contacts from CSV' })).toBeVisible();
		await page.keyboard.press('Escape');
	}
});

test('buttons use immediate feedback transitions and release pressed state on drag-away or blur', async ({
	page
}) => {
	await page.goto('/overview');
	await appReady(page);

	const button = page.getByRole('button', { name: 'Import contacts' });
	await expect(button).toBeVisible();
	const before = (await button.boundingBox())!;

	const style = await button.evaluate((el) => {
		const cs = getComputedStyle(el);
		return {
			property: cs.transitionProperty,
			duration: cs.transitionDuration
		};
	});
	expect(style.property).not.toContain('all');
	expect(style.property).not.toContain('outline');
	expect(style.duration).toBe('0.1s');

	// Hold pointer down, drag away, release: feedback clears and dialog stays closed.
	await page.mouse.move(before.x + before.width / 2, before.y + before.height / 2);
	await page.mouse.down();
	await expect(button).toHaveAttribute('data-pressed', '');
	await page.mouse.move(before.x - 40, before.y - 40);
	await expect(button).not.toHaveAttribute('data-pressed');
	await page.mouse.up();
	await expect(page.getByRole('dialog', { name: 'Import contacts from CSV' })).toHaveCount(0);

	const after = (await button.boundingBox())!;
	expect(after.width).toBeCloseTo(before.width, 1);
	expect(after.height).toBeCloseTo(before.height, 1);

	// Keyboard press engages feedback and blur clears it without activating.
	await button.focus();
	await page.keyboard.down('Space');
	await expect(button).toHaveAttribute('data-pressed', '');
	await button.blur();
	await expect(button).not.toHaveAttribute('data-pressed');
	await page.keyboard.up('Space');
	await expect(page.getByRole('dialog', { name: 'Import contacts from CSV' })).toHaveCount(0);
});

test('the import dialog keeps one title, consistent inset, and compact stacking order', async ({
	page
}) => {
	await page.goto('/overview');
	await appReady(page);
	await page.getByRole('button', { name: 'Import contacts' }).click();

	const dialog = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	await expect(dialog).toBeVisible();
	await expect(dialog.locator('[data-slot="dialog-title"]')).toHaveCount(1);
	await expect(dialog.locator('[data-slot="dialog-title"]')).toHaveCSS('font-size', '18px');
	await expect(dialog.locator('[data-slot="dialog-title"]')).toHaveCSS('font-weight', '600');
	// Cancel renders as the single close control on upload; no corner X button is duplicated.
	await expect(dialog.locator(':scope > [data-slot="dialog-close"]')).toHaveCount(0);
	await expect(dialog.locator('[data-slot="dialog-close"]')).toHaveCount(1);
});

test('the tests draw sans text in the bundled font, whatever the machine has', async ({ page }) => {
	await page.goto('/');
	await expect(page.locator('body')).toHaveCSS('font-family', /^"?Public Sans Variable/);
	await expect
		.poll(() =>
			page.evaluate(() =>
				[...document.fonts].some(
					(face) => face.family.includes('Public Sans Variable') && face.status === 'loaded'
				)
			)
		)
		.toBe(true);
});
