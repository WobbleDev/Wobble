import { type APIRequestContext, type Page } from '@playwright/test';
import { expect, test, testId } from './fixtures.ts';
import { waitForMapInteraction, waitForMapReady, waitForSceneReady } from './map.ts';
import { selectOnMap } from './person.ts';
import { appReady } from './page-ready.ts';
import { answerId, wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { workerUpdateFrom } from './api.ts';
import { scenario as grouped } from './scenarios/mapping-grouped.ts';
import { call } from './calls.ts';

/** Opens the Group popover unless it is already open. */
async function openGroupMenu(page: Page) {
	const trigger = page.getByRole('button', { name: /^Group(:|$)/ });
	if ((await trigger.getAttribute('aria-expanded')) !== 'true') await trigger.click();
	await expect(page.locator('#map-group-by')).toBeVisible();
}

test.use({ reducedMotion: 'reduce' });

async function seedWorksite(request: APIRequestContext) {
	const deptId = testId();
	const roleId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{
				id: deptId,
				name: 'Department',
				kind: 'category',
				options: ['Front of House', 'Back of House']
			},
			{ id: roleId, name: 'Role', kind: 'category', options: ['Server', 'Cook'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const workers = [
		{ name: 'Ada', dept: 'Front of House', role: 'Server' },
		{ name: 'Grace', dept: 'Front of House', role: 'Cook' },
		{ name: 'Lin', dept: 'Back of House', role: 'Server' }
	];
	const ids: string[] = [];

	for (const worker of workers) {
		const created = await call(request, 'createWorker', {
			name: worker.name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({ [deptId]: worker.dept, [roleId]: worker.role }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
		ids.push((await created.json()).worker.id);
	}

	// Two stored relationships, so the ungrouped map has lines to draw.
	const related = await call(
		request,
		'saveWorker',
		{
			name: workers[0].name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({ [deptId]: workers[0].dept, [roleId]: workers[0].role }),
			agitations: [],
			languages: [],
			relationships: [ids[1], ids[2]],
			notes: []
		},
		{ id: ids[0] }
	);
	expect(related.ok()).toBeTruthy();

	return { deptId, roleId, workerIds: ids };
}

/** One Category with two options, two Workers each, and no Relationships. */
async function seedWorkersWithoutRelationships(request: APIRequestContext) {
	const deptId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{
				id: deptId,
				name: 'Department',
				kind: 'category',
				options: ['Front of House', 'Back of House']
			}
		])
	);
	expect(configured.ok()).toBeTruthy();

	for (const [name, dept] of [
		['Ada', 'Front of House'],
		['Grace', 'Front of House'],
		['Lin', 'Back of House'],
		['Noor', 'Back of House']
	] as const) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({ [deptId]: dept }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
	}

	return { deptId };
}

/** Two Categories and a Tag, so the Group by control's exclusions are observable. */
async function seedWorksiteWithATag(request: APIRequestContext) {
	const deptId = testId();
	const roleId = testId();
	const tagId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{
				id: deptId,
				name: 'Department',
				kind: 'category',
				options: ['Front of House', 'Back of House']
			},
			{ id: roleId, name: 'Role', kind: 'category', options: ['Server', 'Cook'] },
			{ id: tagId, name: 'Certifications', kind: 'tag', options: ['First Aid'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const created = await call(request, 'createWorker', {
		name: 'Ada',
		email: '',
		phone: '',
		assessment: 'Unassessed',
		attributes: wireWorkerAttributes({
			[deptId]: 'Front of House',
			[roleId]: 'Server',
			[tagId]: ['First Aid']
		}),
		agitations: [],
		languages: [],
		relationships: [],
		notes: []
	});
	expect(created.status()).toBe(201);

	return { deptId, roleId, tagId };
} /** A four-Worker relationship chain — Ada—Bo—Cy—Di — for reading the Isolate neighbourhood. */
async function seedRelationshipChain(request: APIRequestContext) {
	const names = ['Ada', 'Bo', 'Cy', 'Di'];
	const deptId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const attributes = wireWorkerAttributes({ [deptId]: 'Front of House' });
	const workerIds: string[] = [];

	for (const name of names) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes,
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
		workerIds.push((await created.json()).worker.id);
	}

	// One update per Worker that gains relationships, so each write does not
	// clobber a pair another write already stored: the service replaces the
	// Worker's whole relationship set.
	const chain: [number, string[]][] = [
		[0, [workerIds[1]]],
		[2, [workerIds[1], workerIds[3]]]
	];

	for (const [index, relationships] of chain) {
		const updated = await call(
			request,
			'saveWorker',
			{
				name: names[index],
				email: '',
				phone: '',
				assessment: 'Unassessed',
				attributes,
				agitations: [],
				languages: [],
				relationships,
				notes: []
			},
			{ id: workerIds[index] }
		);
		expect(updated.ok()).toBeTruthy();
	}

	return { workerIds };
}

const mapSurface = (page: Page) => page.getByTestId('relationship-map-surface');
const nodeButtons = (page: Page) => mapSurface(page).locator('button[data-node-id]');
const hullCount = async (page: Page) =>
	Number((await mapSurface(page).getAttribute('data-hull-count')) ?? '0');
const subHullCount = async (page: Page) =>
	Number((await mapSurface(page).getAttribute('data-sub-hull-count')) ?? '0');
const tieCount = async (page: Page) =>
	Number((await mapSurface(page).getAttribute('data-tie-count')) ?? '0');
const zoomOf = async (page: Page) =>
	Number((await mapSurface(page).getAttribute('data-camera-zoom')) ?? '0');

type Point = { x: number; y: number };

/**
 * Where each drawn Worker sits relative to the selected Worker, in world units.
 * Measuring from the selected Worker makes an Isolate neighbourhood and a Free
 * arrangement comparable regardless of where the camera happens to be panned or zoomed.
 */
async function workerOffsetsFromSelection(page: Page): Promise<Point[]> {
	const buttons = nodeButtons(page);

	await expect.poll(() => buttons.count()).toBeGreaterThan(1);

	return buttons.evaluateAll((elements) => {
		const points = elements.map((el) => ({
			x: Number(el.getAttribute('data-world-x') ?? '0'),
			y: Number(el.getAttribute('data-world-y') ?? '0'),
			selected: el.getAttribute('aria-pressed') === 'true'
		}));

		const anchor = points.find((point) => point.selected);
		if (!anchor) throw new Error('No Worker is selected');

		return points.map(({ x, y }) => ({ x: x - anchor.x, y: y - anchor.y }));
	});
}

/** The furthest any Worker moved between two measurements, in CSS pixels. */
function maxDrift(before: readonly Point[], after: readonly Point[]): number {
	expect(after).toHaveLength(before.length);

	return Math.max(
		...before.map((point, index) => Math.hypot(point.x - after[index].x, point.y - after[index].y))
	);
}

/** How far geometry may move and still count as the same layout, relative to its own radius. */
const shapeTolerance = 0.25;

/** A hub with two spokes, and enough unconnected Workers to fill the canvas. */
async function seedSmallNeighbourhood(request: APIRequestContext) {
	const created = await call(
		request,
		'importWorkers',
		Array.from({ length: 18 }, (_, index) => ({
			name: `W${String(index + 1).padStart(2, '0')}`
		}))
	);
	expect(created.ok(), await created.text()).toBeTruthy();

	type DatasetWorker = {
		id: string;
		name: string;
		email: string;
		phone: string;
		assessment: string;
		attributes: Record<string, unknown>;
		agitations: string[];
		languages: string[];
		relationships: string[];
		notes: unknown[];
	};
	const dataset = (await (await call(request, 'loadDataset')).json()) as {
		workers: DatasetWorker[];
	};
	const workerNamed = (name: string) => {
		const worker = dataset.workers.find((entry) => entry.name === name);
		if (!worker) throw new Error(`${name} is missing from the dataset`);
		return worker;
	};

	const hub = workerNamed('W01');
	const related = await call(
		request,
		'saveWorker',
		{
			...workerUpdateFrom(hub),
			relationships: [workerNamed('W02').id, workerNamed('W03').id]
		},
		{ id: hub.id }
	);
	expect(related.ok(), await related.text()).toBeTruthy();

	return { hubId: hub.id };
}

/** The furthest a Worker sits from the selected one, in world units. */
const reachOf = (points: readonly Point[]) =>
	Math.max(...points.map((point) => Math.hypot(point.x, point.y)));

/**
 * The same offsets with their scale divided out. The camera and Isolate's fit both
 * scale the whole set, so comparing these compares the arrangement's shape alone.
 */
const unit = (points: readonly Point[]) =>
	points.map((point) => ({ x: point.x / reachOf(points), y: point.y / reachOf(points) }));

test('a fresh Mapping opens ungrouped with no region outlines', async ({ page, request }) => {
	await seedWorksite(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	// Group by offers None first, then the worksite's Categories.
	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('None');
	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await expect(page.getByRole('option')).toHaveText(['None', 'Department', 'Role']);
	await page.keyboard.press('Escape');

	// None is the default, so it is absent from the URL.
	await expect(page).not.toHaveURL(/group=/);

	// No group regions are drawn — neither outlines nor group labels — but the
	// workers and their relationships stay drawn.
	await expect.poll(() => hullCount(page)).toBe(0);
	await expect(
		page.locator('[data-region-label]').filter({ hasText: 'Front of House' })
	).toHaveCount(0);
	await expect(page.getByRole('button', { name: /, Unassessed, / })).toHaveCount(3);
	await expect.poll(() => tieCount(page)).toBe(2);
});

test('choosing a Category restores region outlines, and None survives a reload', async ({
	page,
	request
}) => {
	const { deptId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);

	await expect.poll(() => hullCount(page)).toBeGreaterThan(0);

	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option').filter({ hasText: 'None' }).click();

	await expect(page).not.toHaveURL(/group=/);
	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('None');

	await page.reload();
	await waitForMapInteraction(page);

	await expect(page).not.toHaveURL(/group=/);
	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('None');
	await expect.poll(() => hullCount(page)).toBe(0);

	// Picking a Category again writes its id back and restores the regions.
	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();

	await expect(page).toHaveURL(new RegExp(`group=${deptId}`));
	await expect.poll(() => hullCount(page)).toBeGreaterThan(0);
});

test('grouped map renders hulls and ties on Canvas 2D without SVG', async ({ page, request }) => {
	const { deptId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect(mapSurface(page).locator('canvas')).toBeAttached();
	await expect(mapSurface(page).locator('svg')).toHaveCount(0);
	await expect.poll(() => hullCount(page)).toBeGreaterThan(0);
	await expect.poll(() => tieCount(page)).toBe(2);
});

for (const nested of [false, true]) {
	test(`selecting a worker in a settled ${nested ? 'nested ' : ''}grouped map keeps placement unchanged`, async ({
		page,
		request
	}) => {
		const { deptId, roleId, workerIds } = await seedWorksite(request);
		await page.goto(`/mapping?group=${deptId}${nested ? `&sub=${roleId}` : ''}`);
		await waitForMapInteraction(page);
		await waitForSceneReady(page);
		const worldPositions = async () =>
			Promise.all(
				workerIds.map(async (id) => {
					const button = mapSurface(page).locator(`button[data-node-id="${id}"]`);
					return {
						x: Number(await button.getAttribute('data-world-x')),
						y: Number(await button.getAttribute('data-world-y'))
					};
				})
			);
		await expect(nodeButtons(page)).toHaveCount(3);
		await expect.poll(() => hullCount(page)).toBeGreaterThan(0);
		if (nested) await expect.poll(() => subHullCount(page)).toBeGreaterThan(0);
		await expect.poll(() => tieCount(page)).toBe(2);
		const before = await worldPositions();
		await page.getByRole('button', { name: /^Ada, / }).click();
		await expect.poll(() => tieCount(page)).toBe(2);
		const after = await worldPositions();
		for (let i = 0; i < before.length; i += 1) {
			expect(after[i].x).toBe(before[i].x);
			expect(after[i].y).toBe(before[i].y);
		}
	});
}

test('the stored layout choice survives None and a re-picked Category', async ({
	page,
	request
}) => {
	const { deptId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);

	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option').filter({ hasText: 'None' }).click();

	await expect(page).not.toHaveURL(/group=/);

	// None takes away the grouping controls only: the Assessment color key and
	// the map's search and filter controls stay available.
	await expect(page.getByRole('group', { name: 'Assessment color key' })).toBeVisible();
	await expect(page.getByLabel('Find a worker')).toBeVisible();
	// The filter controls sit behind the control strip's Filter button, closed
	// until an organizer asks for it. Opening it is what this assertion means.
	await page.getByRole('button', { name: /^Filter/ }).click();
	await expect(page.getByRole('button', { name: 'Reset all' })).toBeVisible();

	await page.keyboard.press('Escape');
	await expect(page.getByRole('button', { name: 'Reset all' })).toBeHidden();
	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();

	// A legacy Force link still opens. Force is retired, so it renders as the one
	// remaining grouping layout — grouped — while the stored choice stays in the
	// address untouched until the organizer changes something.
	await page.goto(`/mapping?group=${deptId}&layout=free`);
	await waitForMapInteraction(page);
	await expect(page).toHaveURL(/layout=free/);

	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option').filter({ hasText: 'None' }).click();

	await expect(page).toHaveURL(/layout=free/);

	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();

	await expect(page).toHaveURL(/layout=free/);
});

test('None drops the Grouping regions and frames the map as one ungrouped body', async ({
	page,
	request
}) => {
	const { deptId } = await seedWorkersWithoutRelationships(request);

	// Two Categories give the grouped map a region per Category.
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await expect.poll(() => hullCount(page)).toBeGreaterThan(0);

	// Choose None: the same Workers stay drawn, but nothing is grouped, so no
	// region is outlined and the map is one stress-laid body.
	await page.goto('/mapping');
	await page.reload();
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	await expect(nodeButtons(page)).toHaveCount(4);
	await expect.poll(() => hullCount(page)).toBe(0);

	// That body is framed inside the canvas instead of running onto the
	// per-Category anchors a grouped map would spread it across.
	await expect
		.poll(
			async () =>
				page.evaluate(() => {
					const surface = document.querySelector('[data-testid="relationship-map-surface"]');
					const canvas = surface?.querySelector('canvas');
					if (!surface || !canvas) return undefined;
					const bounds = surface.getBoundingClientRect();
					const buttons = [...surface.querySelectorAll('button[data-node-id]')];
					if (buttons.length === 0) return false;
					return buttons.every((btn) => {
						const r = btn.getBoundingClientRect();
						const cx = r.left + r.width / 2;
						const cy = r.top + r.height / 2;
						return (
							cx >= bounds.left - 1 &&
							cy >= bounds.top - 1 &&
							cx <= bounds.right + 1 &&
							cy <= bounds.bottom + 1
						);
					});
				}),
			{ timeout: 10_000 }
		)
		.toBe(true);
});

test('the grouped Category view frames everything on the first screen', async ({
	page,
	request
}) => {
	await grouped.build(request);

	// The floor viewport leaves the smallest canvas the surface must fit, so a
	// grouped map that reaches past it is at its most visible here.
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto(grouped.path);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	await expect.poll(() => nodeButtons(page).count()).toBe(36);
	await expect.poll(() => hullCount(page)).toBeGreaterThan(0);

	// First-frame framing is asynchronous, so poll until the fit has settled rather
	// than reading the bounds once and racing the animation.
	await expect
		.poll(
			async () =>
				page.evaluate(() => {
					const surface = document.querySelector('[data-testid="relationship-map-surface"]');
					const canvas = surface?.querySelector('canvas');
					if (!surface || !canvas) return undefined;
					const rect = surface.getBoundingClientRect();
					const buttons = [...surface.querySelectorAll('button[data-node-id]')];
					const labels = [...surface.querySelectorAll('span[data-region-label]')];
					if (buttons.length === 0) return undefined;
					let minX = Infinity;
					let minY = Infinity;
					let maxX = -Infinity;
					let maxY = -Infinity;
					for (const btn of buttons) {
						const r = btn.getBoundingClientRect();
						const cx = r.left + r.width / 2;
						const cy = r.top + r.height / 2;
						minX = Math.min(minX, cx);
						minY = Math.min(minY, cy);
						maxX = Math.max(maxX, cx);
						maxY = Math.max(maxY, cy);
					}
					for (const label of labels) {
						const r = label.getBoundingClientRect();
						minX = Math.min(minX, r.left);
						minY = Math.min(minY, r.top);
						maxX = Math.max(maxX, r.right);
						maxY = Math.max(maxY, r.bottom);
					}

					return {
						inside:
							minX >= rect.left - 1 &&
							minY >= rect.top - 1 &&
							maxX <= rect.right + 1 &&
							maxY <= rect.bottom + 1,
						map: {
							l: Math.round(minX),
							t: Math.round(minY),
							r: Math.round(maxX),
							b: Math.round(maxY)
						},
						canvas: {
							l: Math.round(rect.left),
							t: Math.round(rect.top),
							r: Math.round(rect.right),
							b: Math.round(rect.bottom)
						}
					};
				}),
			{ timeout: 10_000 }
		)
		.toMatchObject({ inside: true });
});

test('grouped region labels carry no assessment bar and keep their worker count', async ({
	page,
	request
}) => {
	const { deptId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await expect.poll(() => page.locator('span[data-region-label]').count()).toBeGreaterThan(0);
	await expect(page.locator('[data-region-mix]')).toHaveCount(0);
	await expect(page.locator('span[data-region-label]').first()).toContainText('·');
});

test('grouped labels clear the chrome and the regions fill the free canvas', async ({
	page,
	request
}) => {
	await grouped.build(request);
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto(grouped.path);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect.poll(() => page.locator('span[data-region-label]').count()).toBeGreaterThan(0);
	await expect
		.poll(
			async () =>
				page.evaluate(() => {
					const surfaceEl = document.querySelector('[data-testid="relationship-map-surface"]');
					const surface = surfaceEl?.getBoundingClientRect();
					const strip = document
						.querySelector('[data-testid="mapping-control-strip"]')
						?.getBoundingClientRect();
					const bar = document
						.querySelector('[data-testid="mapping-bottom-bar"]')
						?.getBoundingClientRect();
					if (!surfaceEl || !surface || !strip || !bar) return undefined;
					const buttons = [...document.querySelectorAll('button[data-node-id]')];
					const labelEls = [...document.querySelectorAll('span[data-region-label]')];
					if (buttons.length === 0 || labelEls.length === 0) return undefined;
					const rawBounds = surfaceEl.getAttribute('data-scene-bounds');
					const zoom = Number(surfaceEl.getAttribute('data-camera-zoom') ?? '0');
					if (!rawBounds || !Number.isFinite(zoom) || zoom <= 0) return undefined;
					const [minX, minY, maxX, maxY] = JSON.parse(rawBounds) as [
						number,
						number,
						number,
						number
					];
					const labels = labelEls.map((label) => label.getBoundingClientRect());
					const freeHeight = bar.top - strip.bottom;
					return {
						labelsClear: labels.every(
							(label) =>
								label.top >= strip.bottom &&
								// The key floats over the bottom-left corner only: a label clears it
								// by not touching its box, wherever else on the canvas it sits.
								(label.bottom <= bar.top || label.right <= bar.left || label.left >= bar.right)
						),
						fills:
							(maxX - minX) * zoom >= surface.width * 0.72 ||
							(maxY - minY) * zoom >= freeHeight * 0.72,
						count: labels.length
					};
				}),
			{ timeout: 10_000 }
		)
		.toMatchObject({ labelsClear: true, fills: true });
});

test('Isolate keeps the neighbourhood shape, and survives choosing None', async ({
	page,
	request
}) => {
	const { deptId, workerIds } = await seedWorksite(request);

	// Ada is the selected Worker, with Grace and Lin related to her.
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);

	const isolate = page.getByTestId('relationship-map-canvas').getByRole('button', {
		name: 'Isolate'
	});
	await expect(isolate).toHaveAttribute('aria-pressed', 'false');
	const before = await workerOffsetsFromSelection(page);
	expect(before).toHaveLength(3);

	await isolate.click();
	await expect(isolate).toHaveAttribute('aria-pressed', 'true');
	await expect(page).toHaveURL(/iso=1/);
	await expect(page).not.toHaveURL(/layout=/);

	// Isolate spreads the neighbourhood and the camera rescales, but the shape it
	// had on the whole map is the shape it keeps: compare the offsets with their
	// scale divided out.
	const isolated = await workerOffsetsFromSelection(page);
	expect(isolated).toHaveLength(3);
	expect(maxDrift(unit(before), unit(isolated))).toBeLessThan(shapeTolerance);

	// Choosing None drops the grouping; Isolate is a focus, not a layout, so it stays.
	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option').filter({ hasText: 'None' }).click();

	await expect(page).not.toHaveURL(/group=/);
	await expect(page).toHaveURL(/iso=1/);
	await expect(isolate).toHaveAttribute('aria-pressed', 'true');
	await expect(nodeButtons(page)).toHaveCount(3);
});

test('Isolate spreads a small neighbourhood, and gives the whole map back', async ({
	page,
	request
}) => {
	const { hubId } = await seedSmallNeighbourhood(request);

	// A hub with two spokes in a worksite of eighteen: the neighbourhood is a tiny
	// part of a map that fills the canvas.
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await selectOnMap(page, hubId);
	await expect(nodeButtons(page)).toHaveCount(18);

	// Start at the whole-map fit. The open dossier narrows the canvas, so some arrangements fit
	// below 100% here.
	await page.getByRole('button', { name: 'Reset zoom' }).click();
	await waitForSceneReady(page);
	const before = await workerOffsetsFromSelection(page);
	const zoomBefore = await zoomOf(page);

	const isolate = page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' });
	await isolate.click();
	await waitForSceneReady(page);
	await expect(nodeButtons(page)).toHaveCount(3);

	// Isolate zooms in to frame the small neighbourhood.
	await expect
		.poll(() => zoomOf(page), { message: 'Isolate zooms in on the neighbourhood' })
		.toBeGreaterThan(zoomBefore);

	// Leaving Isolate gives the whole map back, with the arrangement and camera zoom it had.
	await isolate.click();
	await waitForSceneReady(page);
	await expect(nodeButtons(page)).toHaveCount(18);
	await expect
		.poll(() => zoomOf(page), { message: 'the camera returns to its previous zoom' })
		.toBeCloseTo(zoomBefore, 3);
	const restored = await workerOffsetsFromSelection(page);
	expect(maxDrift(unit(before), unit(restored))).toBeLessThan(shapeTolerance);
});

test('None clears and disables Sub-group by, and a Category re-enables it', async ({
	page,
	request
}) => {
	const { deptId, roleId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}&sub=${roleId}`);
	await waitForMapInteraction(page);

	await openGroupMenu(page);
	const subGroup = page.locator('#map-sub-group-by');
	await expect(subGroup).toHaveText('Role');

	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option').filter({ hasText: 'None' }).click();

	// Choosing None is clear-and-forget: the sub-grouping and its URL parameter go.
	await expect(page).not.toHaveURL(/sub=/);
	await expect(page).not.toHaveURL(/group=/);

	// A second, nested partition needs a primary group, so the control stays
	// visible but is disabled — the native `disabled` state that assistive
	// technology announces.
	await expect(subGroup).toBeVisible();
	await expect(subGroup).toHaveText('None');
	await expect(subGroup).toBeDisabled();

	// Picking a Category again re-enables it, offering the remaining Category.
	await openGroupMenu(page);
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();

	await expect(subGroup).toBeEnabled();

	await subGroup.click();
	await expect(page.getByRole('option')).toHaveText(['None', 'Role']);
});

test('no Sub-group by control is shown with fewer than two Categories', async ({
	page,
	request
}) => {
	const { deptId } = await seedWorkersWithoutRelationships(request);
	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);

	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('Department');
	await expect(page.locator('#map-sub-group-by')).toHaveCount(0);
	await page.keyboard.press('Escape');
	await expect(page.getByRole('button', { name: /^Group(:|$)/ })).toHaveText('Group: Department');
});

test('"Reset all" returns a grouped Mapping to ungrouped', async ({ page, request }) => {
	const { deptId, roleId } = await seedWorksite(request);
	await page.goto(`/mapping?group=${deptId}&sub=${roleId}`);
	await waitForMapInteraction(page);

	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('Department');

	await page.getByRole('button', { name: /^Filter/ }).click();
	await page.getByRole('button', { name: 'Reset all' }).click();

	await expect(page).not.toHaveURL(/group=/);
	await expect(page).not.toHaveURL(/sub=/);
	await openGroupMenu(page);
	await expect(page.getByLabel('Group by', { exact: true })).toHaveText('None');
	await expect.poll(() => hullCount(page)).toBe(0);
});

test('Group by offers None and every Attribute, including a Multi-Select Tag', async ({
	page,
	request
}) => {
	await seedWorksiteWithATag(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	await openGroupMenu(page);
	await page.getByLabel('Group by', { exact: true }).click();

	// None first, then every Attribute: a Multi-Select Tag may group whenever its
	// selections resolve to one displayed region per Worker, so it is offered too.
	await expect(page.getByRole('option')).toHaveText([
		'None',
		'Department',
		'Role',
		'Certifications'
	]);
});

test('the Isolate focus ghosts the second degree and removes the rest', async ({
	page,
	request
}) => {
	const { workerIds } = await seedRelationshipChain(request);

	// Ada is the focus: Bo is one hop out, Cy two, and Di three — off the map.
	await page.goto('/mapping?layout=isolated');
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);
	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();

	await expect(
		page.getByTestId('relationship-map-canvas').getByRole('button', { name: 'Isolate' })
	).toHaveAttribute('aria-pressed', 'true');

	// The Fade/Remove control is gone: neither of its toggle items remains.
	await expect(page.getByRole('radio', { name: /outside the Isolated view/ })).toHaveCount(0);

	const ada = page.getByRole('button', { name: /^Ada, / });
	const bo = page.getByRole('button', { name: /^Bo, / });
	const cy = page.getByRole('button', { name: /^Cy, / });

	// The focus, its neighbour, and the ghosted second degree are drawn; the third
	// hop is off the map.
	await expect(nodeButtons(page)).toHaveCount(3);
	await expect(page.getByRole('button', { name: /^Di, / })).toHaveCount(0);

	// The neighbourhood's own Relationships are drawn with it: Ada—Bo, and the
	// faded Bo—Cy that says how Cy is reached. Cy's tie to Di is off the map with
	// Di, and two second-degree workers are never wired to each other.
	await expect.poll(() => tieCount(page)).toBe(2);

	// Only the second-degree worker carries the ghosted marker; the focus and its
	// direct neighbour do not.
	await expect(ada).not.toHaveAttribute('data-ghosted', 'true');
	await expect(bo).not.toHaveAttribute('data-ghosted', 'true');
	await expect(cy).toHaveAttribute('data-ghosted', 'true');

	// A link carrying the removed mode still opens the fixed reading, and the
	// stale parameter survives load — the address is not rewritten on load.
	await page.goto('/mapping?layout=isolated&fm=hide');
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);
	await expect(page).toHaveURL(/fm=hide/);
	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();
	await expect(nodeButtons(page)).toHaveCount(3);

	// Escape clears the selection, which ends Isolate and draws everyone again.
	await page.getByRole('button', { name: /^Ada, / }).focus();
	await page.keyboard.press('Escape');
	await expect(nodeButtons(page)).toHaveCount(4);
	await expect(page).not.toHaveURL(/iso=|sel=/);

	// Isolating again from the selection works from the toggle.
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);
	await expect(nodeButtons(page)).toHaveCount(4);
	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();
	await expect(nodeButtons(page)).toHaveCount(3);
	await page.goto('/mapping?layout=isolated&fm=hide');
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);
	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();

	// The next write drops the stale parameter from the address.
	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();
	await expect(page).not.toHaveURL(/fm=/);
});

/** Ada—Bo, with Bo tied to Cy and Di, and a Cy—Di tie joining the two-second-degree pair. */
async function seedSecondDegreeTie(request: APIRequestContext) {
	const deptId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const names = ['Ada', 'Bo', 'Cy', 'Di'];
	const attributes = wireWorkerAttributes({ [deptId]: 'Front of House' });
	const workerIds: string[] = [];

	for (const name of names) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes,
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status(), await created.text()).toBe(201);
		workerIds.push((await created.json()).worker.id);
	}

	// One update per Worker that gains relationships, so each write does not
	// clobber a pair another write already stored.
	const wiring: [number, string[]][] = [
		[0, [workerIds[1]]],
		[1, [workerIds[0], workerIds[2], workerIds[3]]],
		[2, [workerIds[1], workerIds[3]]],
		[3, [workerIds[1], workerIds[2]]]
	];

	for (const [index, relationships] of wiring) {
		const updated = await call(
			request,
			'saveWorker',
			{
				name: names[index],
				email: '',
				phone: '',
				assessment: 'Unassessed',
				attributes,
				agitations: [],
				languages: [],
				relationships,
				notes: []
			},
			{ id: workerIds[index] }
		);
		expect(updated.ok()).toBeTruthy();
	}

	return { workerIds };
}

test('Isolate leaves two second-degree workers unwired', async ({ page, request }) => {
	const { workerIds } = await seedSecondDegreeTie(request);

	// Ada is the focus: Bo is one Relationship out, and Cy and Di are two — as
	// well as being related to each other.
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await selectOnMap(page, workerIds[0]);
	await expect(nodeButtons(page)).toHaveCount(4);
	await expect.poll(() => tieCount(page)).toBe(4);

	await page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' })
		.click();

	// Everyone is still in the neighbourhood, but the Cy—Di tie lies at the rim of
	// it rather than a way through it, so the map draws three ties and not four.
	await expect(nodeButtons(page)).toHaveCount(4);
	await expect.poll(() => tieCount(page)).toBe(3);
});

async function seedAssessed(request: APIRequestContext) {
	const deptId = testId();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok()).toBeTruthy();
	const ids: Record<string, string> = {};
	for (const [name, assessment] of [
		['Hank', 'Hostile'],
		['Sue', 'Supporter']
	]) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment,
			attributes: wireWorkerAttributes({ [deptId]: 'Front of House' }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status(), await created.text()).toBe(201);
		ids[name] = (await created.json()).worker.id;
	}
	return ids;
}

test('the Hostile key button hides and restores Hostile workers', async ({ page, request }) => {
	await seedAssessed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	const hank = page.getByRole('button', { name: /^Hank, Hostile/ });
	await expect(hank).toBeAttached();

	const key = page
		.getByRole('group', { name: 'Assessment color key' })
		.getByRole('button', { name: /^Hostile,/ });
	await key.click();
	await expect(key).toHaveAttribute('aria-pressed', 'false');
	await expect(hank).toHaveCount(0);

	await key.click();
	await expect(key).toHaveAttribute('aria-pressed', 'true');
	await expect(hank).toBeAttached();
});

test('Clear filters in the Filter panel offers Undo, and Undo restores the filter', async ({
	page,
	request
}) => {
	await seedAssessed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	const hank = page.getByRole('button', { name: /^Hank, Hostile/ });
	const key = page
		.getByRole('group', { name: 'Assessment color key' })
		.getByRole('button', { name: /^Hostile,/ });
	await key.click();
	await expect(hank).toHaveCount(0);

	await page.getByRole('button', { name: /^Filter/ }).click();
	await page.getByRole('button', { name: 'Clear filters' }).click();
	await expect(hank).toBeAttached();

	await page.getByRole('button', { name: 'Undo', exact: true }).click();
	await expect(hank).toHaveCount(0);
	await expect(key).toHaveAttribute('aria-pressed', 'false');
});

test("the empty map's Clear filters button is reachable above the drawing", async ({
	page,
	request
}) => {
	await seedAssessed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	const hank = page.getByRole('button', { name: /^Hank, Hostile/ });
	const keys = page.getByRole('group', { name: 'Assessment color key' });
	for (const assessment of [
		'Leader',
		'Activist',
		'Supporter',
		'Disengaged',
		'Hostile',
		'Unassessed'
	]) {
		await keys.getByRole('button', { name: new RegExp(`^${assessment},`) }).click();
	}
	await expect(page.getByText('No workers match the current filters.')).toBeVisible();

	const clear = page.getByRole('button', { name: 'Clear filters' });
	await expect(clear).toBeVisible();
	const hitTarget = await clear.evaluate((button) => {
		const { x, y, width, height } = button.getBoundingClientRect();
		const hit = document.elementFromPoint(x + width / 2, y + height / 2);
		return hit === button || button.contains(hit);
	});
	expect(hitTarget).toBe(true);

	await clear.click();
	await expect(page.getByText('No workers match the current filters.')).toHaveCount(0);
	await expect(hank).toBeAttached();
});

test('Open in Workers carries the selected worker to the inspector', async ({ page, request }) => {
	const ids = await seedAssessed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await selectOnMap(page, ids.Sue);

	await page.getByRole('link', { name: 'Open in Workers' }).click();
	await expect(page).toHaveURL(/\/workers$/);
	await expect(page.getByRole('complementary', { name: 'Worker details: Sue' })).toBeVisible();
});
test.describe('E6 folds product-gap-03 mapping reading', () => {
	type Seeded = {
		departmentId: string;
		rolesId: string;
		workerIds: Record<string, string>;
	};

	async function seedFixture(request: APIRequestContext): Promise<Seeded> {
		const suffix = testId().slice(0, 8);
		const departmentId = `department-${suffix}`;
		const rolesId = `roles-${suffix}`;

		const configured = await call(
			request,
			'saveAttributes',
			wireDefinitions([
				{
					id: departmentId,
					name: 'Department',
					kind: 'category',
					options: ['Packing', 'Delivery', 'No Department']
				},
				{ id: rolesId, name: 'Roles', kind: 'tag', options: ['Trainer', 'Steward'] }
			])
		);
		expect(configured.ok(), await configured.text()).toBeTruthy();

		const people = [
			{ name: 'Alex', assessment: 'Leader', department: 'Packing', roles: ['Trainer'] },
			{
				name: 'Blair',
				assessment: 'Supporter',
				department: 'Delivery',
				roles: ['Trainer', 'Steward']
			},
			{ name: 'Casey', assessment: 'Unassessed', department: '', roles: [] },
			{ name: 'Drew', assessment: 'Activist', department: 'No Department', roles: [] }
		] as const;

		const workerIds: Record<string, string> = {};
		for (const person of people) {
			const created = await call(request, 'createWorker', {
				name: person.name,
				email: '',
				phone: '',
				assessment: person.assessment,
				attributes: wireWorkerAttributes({
					[departmentId]: person.department,
					[rolesId]: person.roles
				}),
				agitations: [],
				languages: [],
				relationships: [],
				notes: []
			});
			expect(created.status(), await created.text()).toBe(201);
			workerIds[person.name] = ((await created.json()) as { worker: { id: string } }).worker.id;
		}

		// The fixture's two Relationships, written after every Worker exists.
		await putWorker(request, workerIds.Alex, {
			name: 'Alex',
			assessment: 'Leader',
			attributes: wireWorkerAttributes({ [departmentId]: 'Packing', [rolesId]: ['Trainer'] }),
			relationships: [workerIds.Blair]
		});
		await putWorker(request, workerIds.Blair, {
			name: 'Blair',
			assessment: 'Supporter',
			attributes: wireWorkerAttributes({
				[departmentId]: 'Delivery',
				[rolesId]: ['Trainer', 'Steward']
			}),
			relationships: [workerIds.Alex, workerIds.Casey]
		});

		return { departmentId, rolesId, workerIds };
	}

	/** Replaces one Worker's record; the fixture only needs Relationships to change. */
	async function putWorker(
		request: APIRequestContext,
		id: string,
		worker: {
			name: string;
			assessment: string;
			attributes: Record<string, string | string[]>;
			relationships: string[];
		}
	): Promise<void> {
		const updated = await call(
			request,
			'saveWorker',
			{
				name: worker.name,
				email: '',
				phone: '',
				assessment: worker.assessment,
				attributes: worker.attributes,
				agitations: [],
				languages: [],
				relationships: worker.relationships,
				notes: []
			},
			{ id }
		);
		expect(updated.ok(), await updated.text()).toBeTruthy();
	}

	/** Renames the Attribute while keeping every answer id, then reloads the view. */
	async function renameDepartmentToTeam(
		request: APIRequestContext,
		page: Page,
		seeded: Seeded,
		path: string
	): Promise<void> {
		const renamed = await call(
			request,
			'saveAttributes',
			wireDefinitions([
				{
					id: seeded.departmentId,
					name: 'Team',
					kind: 'category',
					options: ['Packing', 'Delivery', 'No Department']
				},
				{ id: seeded.rolesId, name: 'Roles', kind: 'tag', options: ['Trainer', 'Steward'] }
			])
		);
		expect(renamed.ok(), await renamed.text()).toBeTruthy();
		await page.goto(path);
		await appReady(page);
	}

	/** The text or accessible name a map region label carries at full length. */
	function regionReading(page: Page, key: string): Promise<string> {
		return page
			.locator(`[data-region-label="${key}"]`)
			.evaluate((label) => label.getAttribute('aria-label') ?? label.textContent ?? '');
	}
	test('@product-gap-03 Mapping labels the system region and its table row by the same rule', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		const grouping = `/mapping?group=${seeded.departmentId}`;
		await page.goto(grouping);
		await waitForMapReady(page);

		// The visual region for no answer reads No Department and, because a real answer
		// collides with it, carries the secondary description; the real answer does not.
		expect(await regionReading(page, '__unassigned')).toContain('No Department (No selection)');
		expect(await regionReading(page, answerId(seeded.departmentId, 'No Department'))).toContain(
			'No Department'
		);

		// The assistive table names the same region, and only the system reading carries
		// the collision's secondary description.
		const caseyRow = page.locator('[data-map-table-row]').filter({ hasText: 'Casey' });
		await expect(caseyRow).toBeAttached();
		await expect(caseyRow.getByRole('cell', { name: /No Department/ })).toContainText(
			'No selection'
		);
		const drewRow = page.locator('[data-map-table-row]').filter({ hasText: 'Drew' });
		await expect(drewRow.getByRole('cell', { name: 'No Department', exact: true })).toBeAttached();
		await expect(drewRow).not.toContainText('No selection');

		// A rename moves both fallbacks together.
		await renameDepartmentToTeam(request, page, seeded, grouping);
		await waitForMapReady(page);
		expect(await regionReading(page, '__unassigned')).toContain('No Team');
		expect(await regionReading(page, answerId(seeded.departmentId, 'No Department'))).toContain(
			'No Department'
		);
		const renamedCasey = page.locator('[data-map-table-row]').filter({ hasText: 'Casey' });
		await expect(renamedCasey.getByRole('cell', { name: /No Team/ })).toBeAttached();
		await expect(renamedCasey).not.toContainText('No selection');
	});
});
