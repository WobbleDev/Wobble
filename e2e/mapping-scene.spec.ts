/**
 * The Mapping drawing contract on the Canvas 2D lab surface, on captured datasets so every
 * identity is fixed.
 *
 * The Rust solver lays out the scene once per worksite/grouping. Afterwards the camera moves
 * the view (pan, zoom, drag-pan, Reset), hover and selection move no world positions, and
 * resize after a manual pan keeps the camera where the organizer put it.
 */
import type { APIRequestContext, Locator, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForMapReady, waitForSceneReady } from './map.ts';
import { selectOnMap } from './person.ts';
import free from './fixtures/mapping-reset-zoom-free.json' with { type: 'json' };
import subgrouped from './fixtures/mapping-reset-zoom-subgrouped.json' with { type: 'json' };
import { randomUUID } from 'node:crypto';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { observeWrites } from './api.ts';
import { call, onCall } from './calls.ts';

test.use({ reducedMotion: 'reduce' });

/** A captured scene: the structure `open` reads, shared by every fixture file. */
type Fixture = {
	url: string;
	viewport: { width: number; height: number };
	dataset: unknown;
};
type Xy = { x: number; y: number };
type Rect = { left: number; top: number; right: number; bottom: number };
type Reading = {
	scene: string;
	solves: number;
	cameraRevision: number;
	camera: { x: number; y: number; zoom: number };
	tieCount: number;
	dots: Record<string, Xy>;
	names: Record<string, Rect>;
	headings: Record<string, Rect>;
	usable: Rect;
	chrome: { id: string; box: Rect }[];
};

const surface = (page: Page) => page.getByTestId('relationship-map-surface');
const zoomIn = (page: Page) => page.getByRole('button', { name: 'Zoom in', exact: true });
const reset = (page: Page) => page.getByRole('button', { name: 'Reset zoom', exact: true });

async function open(
	page: Page,
	fixture: Fixture,
	url = fixture.url,
	viewport = fixture.viewport,
	motion: 'reduce' | 'no-preference' = 'reduce'
) {
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: fixture.dataset, edit: null } })
	);
	await page.setViewportSize(viewport);
	await page.emulateMedia({ colorScheme: 'light', reducedMotion: motion });
	await page.goto(url);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
}

/** Everything exposed by the Canvas 2D surface and its accessible overlay. */
function read(page: Page): Promise<Reading> {
	return page.evaluate(async () => {
		await new Promise<void>((done) =>
			requestAnimationFrame(() => requestAnimationFrame(() => done()))
		);
		const root = document.querySelector<HTMLElement>('[data-testid="relationship-map-surface"]')!;
		const rectOf = (el: Element): Rect => {
			const { left, top, right, bottom } = el.getBoundingClientRect();
			return { left, top, right, bottom };
		};
		const canvas = rectOf(root);
		const strip = document.querySelector('[data-testid="mapping-control-strip"]');
		const stripBox = strip ? rectOf(strip) : undefined;
		return {
			scene: root.dataset.sceneRevision ?? '',
			solves: Number(root.dataset.layoutSolves ?? '0'),
			cameraRevision: Number(root.dataset.cameraRevision ?? '0'),
			camera: {
				x: Number(root.dataset.cameraX ?? '0'),
				y: Number(root.dataset.cameraY ?? '0'),
				zoom: Number(root.dataset.cameraZoom ?? '1')
			},
			tieCount: Number(root.dataset.tieCount ?? '0'),
			dots: Object.fromEntries(
				[...root.querySelectorAll<HTMLButtonElement>('button[data-node-id]')].map((button) => [
					button.dataset.nodeId!,
					{ x: Number(button.dataset.worldX), y: Number(button.dataset.worldY) }
				])
			),
			names: Object.fromEntries(
				[...root.querySelectorAll<HTMLSpanElement>('span[data-node-label]')].map((span) => [
					span.dataset.nodeLabel!,
					rectOf(span)
				])
			),
			headings: Object.fromEntries(
				[...root.querySelectorAll<HTMLSpanElement>('span[data-region-label]')].map((span) => [
					span.dataset.regionLabel!,
					rectOf(span)
				])
			),
			usable: { ...canvas, top: Math.max(canvas.top, stripBox?.bottom ?? canvas.top) },
			chrome: ['mapping-bottom-bar', 'mapping-dot-key'].flatMap((testId) => {
				const el = document.querySelector(`[data-testid="${testId}"]`);
				if (!el) return [];
				const box = rectOf(el);
				return box.top < canvas.bottom && box.bottom > canvas.top ? [{ id: testId, box }] : [];
			})
		};
	});
}

function clippedNames(reading: Reading, tolerancePx = 1): string[] {
	const { usable } = reading;
	return Object.entries(reading.names).flatMap(([id, box]) => {
		const outside =
			box.left < usable.left - tolerancePx ||
			box.right > usable.right + tolerancePx ||
			box.top < usable.top - tolerancePx ||
			box.bottom > usable.bottom + tolerancePx;
		return outside ? [id] : [];
	});
}

const screenCentre = async (page: Page, selector: string) => {
	const box = (await page.locator(selector).first().boundingBox())!;
	return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
};

async function dragFrom(page: Page, from: Xy, by: Xy) {
	await page.mouse.move(from.x, from.y);
	await page.mouse.down();
	await page.mouse.move(from.x + by.x, from.y + by.y, { steps: 8 });
	await page.mouse.up();
}

/** Moves the pointer off the map so hover ends. */
async function pointerAway(page: Page) {
	await page.mouse.move(1, 1);
}

test('Free: the first drawing is inside bounds, and hover or selection moves no world positions', async ({
	page
}) => {
	await open(page, free);
	const before = await settled(() => read(page));
	expect(clippedNames(before)).toEqual([]);
	expect(Object.keys(before.names).length).toBeGreaterThan(0);

	const unnamed = Object.keys(before.dots).find((id) => !(id in before.names))!;
	expect(unnamed, 'a Worker without a standing name').toBeDefined();
	await page.locator(`button[data-node-id="${unnamed}"]`).hover();
	await expect(page.locator(`span[data-node-label="${unnamed}"]`)).toHaveCount(1);
	const hovered = await settled(() => read(page));
	expect(hovered.dots).toEqual(before.dots);
	expect(hovered.scene).toBe(before.scene);
	await pointerAway(page);
	await expect(page.locator(`span[data-node-label="${unnamed}"]`)).toHaveCount(0);

	await page.locator(`button[data-node-id="${unnamed}"]`).click();
	await expect(page.locator(`button[data-node-id="${unnamed}"]`)).toHaveAttribute(
		'aria-pressed',
		'true'
	);
	const selected = await settled(() => read(page));
	expect(selected.dots).toEqual(before.dots);
	expect(selected.scene).toBe(before.scene);
	expect(selected.tieCount).toBe(before.tieCount);
});

test('Free: zoom, pan and Reset change the camera only', async ({ page }) => {
	await open(page, free);
	const before = await settled(() => read(page));
	await zoomIn(page).click();
	await zoomIn(page).click();
	await expect
		.poll(async () => (await read(page)).camera.zoom)
		.toBeGreaterThan(before.camera.zoom * 1.2);
	await surface(page).focus();
	await page.keyboard.press('ArrowRight');
	await page.keyboard.press('ArrowDown');
	await waitForSceneReady(page);

	const moved = await read(page);
	expect(moved.dots).toEqual(before.dots);
	expect(moved.tieCount).toBe(before.tieCount);
	expect(moved.scene).toBe(before.scene);
	expect(moved.solves).toBe(before.solves);

	await reset(page).click({ timeout: 1500 });
	await waitForSceneReady(page);
	await expect.poll(async () => (await read(page)).camera.zoom).toBeCloseTo(before.camera.zoom, 3);
	const back = await read(page);
	expect(back.dots).toEqual(before.dots);
	expect(back.scene).toBe(before.scene);
	expect(clippedNames(back)).toEqual([]);
});

test('a grouping change produces a new scene with headings, and returning restores Free', async ({
	page
}) => {
	await open(page, free);
	const before = await settled(() => read(page));
	expect(Object.keys(before.headings)).toHaveLength(0);

	await page.getByRole('button', { name: /^Group(:|$)/ }).click();
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();
	await waitForSceneReady(page);
	const grouped = await settled(() => read(page));
	expect(grouped.scene).not.toBe(before.scene);
	expect(Object.keys(grouped.headings).length).toBeGreaterThan(0);
	expect(clippedNames(grouped)).toEqual([]);

	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'None' }).click();
	await waitForSceneReady(page);
	const again = await settled(() => read(page));
	expect(Object.keys(again.headings)).toHaveLength(0);
	expect(Object.keys(again.dots).sort()).toEqual(Object.keys(before.dots).sort());
});

test('dragging pans without moving geometry, and the keyboard selects and clears a Worker', async ({
	page
}) => {
	await open(page, free);
	const before = await settled(() => read(page));
	const id = Object.keys(before.dots)[0];
	const start = await screenCentre(page, `button[data-node-id="${id}"]`);
	await dragFrom(page, start, { x: 50, y: 30 });
	await waitForSceneReady(page);

	const after = await read(page);
	expect(-(after.camera.x - before.camera.x) * before.camera.zoom).toBeCloseTo(50, 0);
	expect(-(after.camera.y - before.camera.y) * before.camera.zoom).toBeCloseTo(30, 0);
	expect(after.dots).toEqual(before.dots);

	const dot = page.locator(`button[data-node-id="${id}"]`);
	await dot.focus();
	await page.keyboard.press('Enter');
	await expect(dot).toHaveAttribute('aria-pressed', 'true');
	await page.keyboard.press('Escape');
	await expect(dot).toHaveAttribute('aria-pressed', 'false');
});

test('Grouped and nested headings are visible and stay attached through zoom, pan, and resize', async ({
	page
}) => {
	await open(page, subgrouped);
	const before = await settled(() => read(page));
	expect(Object.keys(before.headings).length).toBeGreaterThan(0);
	expect(
		await page.locator('span[data-region-label][data-hull-depth="1"]').count()
	).toBeGreaterThan(0);

	await zoomIn(page).click();
	await surface(page).focus();
	await page.keyboard.press('ArrowRight');
	await waitForSceneReady(page);
	const panned = await read(page);
	expect(panned.dots).toEqual(before.dots);
	expect(panned.solves).toBe(before.solves);

	await page.setViewportSize({ width: 900, height: 1200 });
	await waitForSceneReady(page);
	const after = await read(page);
	expect(after.camera.x).toBeCloseTo(panned.camera.x, 2);
	expect(after.camera.y).toBeCloseTo(panned.camera.y, 2);
	expect(after.camera.zoom).toBeCloseTo(panned.camera.zoom, 3);
	expect(after.dots).toEqual(before.dots);
	expect(after.solves).toBe(before.solves);
});

test('normal motion reports a completed camera after a grouping change', async ({ page }) => {
	await open(page, free, free.url, free.viewport, 'no-preference');
	const before = await read(page);
	await page.getByRole('button', { name: /^Group(:|$)/ }).click();
	await page.locator('#map-group-by').click();
	await page.getByRole('option', { name: 'Department' }).click();
	await expect(surface(page)).not.toHaveAttribute('data-scene-revision', before.scene);
	await waitForSceneReady(page, { cameraAfter: before.cameraRevision });
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
	await expect(surface(page)).not.toHaveAttribute('data-scene-error', /.+/);
});

test('a selected isolated Worker completes readiness without a second navigation', async ({
	page
}) => {
	const id = free.dataset.workers[0].id;
	await open(page, free, '/mapping');
	await selectOnMap(page, id);
	await page.getByRole('button', { name: 'Isolate' }).click();
	await expect(page.locator(`button[data-node-id="${id}"]`)).toHaveAttribute(
		'aria-pressed',
		'true'
	);
	await expect(surface(page)).toHaveAttribute('data-scene-ready', 'true');
});

test.describe('E6 folds product-gap-11 Highlight queries', () => {
	type Seeded = {
		languages: Record<string, string>;
		workerIds: Record<string, string>;
		departmentId: string;
	};

	const workerNames = ['Alex', 'Blair', 'Casey', 'Drew'] as const;

	async function createLanguages(request: APIRequestContext): Promise<Record<string, string>> {
		const languages: Record<string, string> = {};
		for (const name of ['English', 'Spanish']) {
			const created = await call(request, 'addLanguage', { name });
			expect(created.ok(), await created.text()).toBeTruthy();
			languages[name] = ((await created.json()) as { language: { id: string } }).language.id;
		}
		return languages;
	}

	/**
	 * The acceptance fixture: Alex English (Packing), Blair Spanish (Delivery), Casey English
	 * and Spanish (no Department), Drew none (Delivery). Alex-Blair and Blair-Casey are related.
	 */
	async function seedFixture(request: APIRequestContext): Promise<Seeded> {
		const languages = await createLanguages(request);
		const departmentId = randomUUID();
		const configured = await call(
			request,
			'saveAttributes',
			wireDefinitions([
				{ id: departmentId, name: 'Department', kind: 'category', options: ['Packing', 'Delivery'] }
			])
		);
		expect(configured.ok(), await configured.text()).toBeTruthy();

		const fixtures = [
			{ name: 'Alex', assessment: 'Leader', languages: ['English'], department: 'Packing' },
			{ name: 'Blair', assessment: 'Supporter', languages: ['Spanish'], department: 'Delivery' },
			{
				name: 'Casey',
				assessment: 'Unassessed',
				languages: ['English', 'Spanish'],
				department: ''
			},
			{ name: 'Drew', assessment: 'Activist', languages: [], department: 'Delivery' }
		] as const;
		const workerIds: Record<string, string> = {};

		for (const worker of fixtures) {
			const created = await call(request, 'createWorker', {
				name: worker.name,
				email: '',
				phone: '',
				assessment: worker.assessment,
				attributes: wireWorkerAttributes({ [departmentId]: worker.department }),
				agitations: [],
				languages: worker.languages.map((name) => languages[name]),
				relationships: [],
				notes: []
			});
			expect(created.status(), await created.text()).toBe(201);
			workerIds[worker.name] = ((await created.json()) as { worker: { id: string } }).worker.id;
		}

		for (const [name, relationships] of [
			['Alex', ['Blair']],
			['Blair', ['Alex', 'Casey']],
			['Casey', ['Blair']]
		] as const) {
			const fixture = fixtures.find((worker) => worker.name === name)!;
			const updated = await call(
				request,
				'saveWorker',
				{
					name,
					email: '',
					phone: '',
					assessment: fixture.assessment,
					attributes: wireWorkerAttributes({ [departmentId]: fixture.department }),
					agitations: [],
					languages: fixture.languages.map((language) => languages[language]),
					relationships: relationships.map((other) => workerIds[other]),
					notes: []
				},
				{ id: workerIds[name] }
			);
			expect(updated.ok(), await updated.text()).toBeTruthy();
		}

		return { languages, workerIds, departmentId };
	}

	async function openMapping(page: Page, search = ''): Promise<void> {
		await page.setViewportSize({ width: 1440, height: 900 });
		await page.goto(`/mapping${search}`);
		await waitForMapReady(page, 15000);
		await expect(page.getByRole('region', { name: 'Map table' })).toBeAttached();
	}

	function hqParam(field: string, operator: 'any' | 'all' | 'none', values: string[]): string {
		const query = { v: 1, m: 'all', r: [{ f: field, o: operator, v: values }] };
		return `hq=${encodeURIComponent(JSON.stringify(query))}`;
	}

	const LANGUAGES = 'l';

	function spanishHq(seeded: Seeded): string {
		return hqParam(LANGUAGES, 'any', [seeded.languages.Spanish]);
	}

	const highlightRule = (page: Page, index: number) =>
		page.getByTestId('highlight-rule').nth(index);
	const highlightGroup = (page: Page, index = 0) => page.getByTestId('highlight-group').nth(index);
	const highlightKey = (page: Page) => page.getByTestId('highlight-key');
	const nodeFor = (page: Page, workerId: string) =>
		page.locator(`button[data-node-id="${workerId}"]`);
	const drawnNodes = (page: Page) => page.locator('button[data-node-id]');

	async function openHighlight(page: Page): Promise<void> {
		await page.getByTestId('highlight-trigger').click();
		await expect(page.getByTestId('highlight-group').first()).toBeVisible();
	}

	async function closeHighlight(page: Page): Promise<void> {
		await page.keyboard.press('Escape');
		await expect(page.getByTestId('highlight-group')).toHaveCount(0);
	}

	async function pickOption(page: Page, trigger: Locator, name: string): Promise<void> {
		await trigger.click();
		await page.getByRole('option', { name, exact: true }).click();
	}

	async function setRule(
		page: Page,
		index: number,
		{ field, operator, values = [] }: { field?: string; operator?: string; values?: string[] }
	): Promise<void> {
		const rule = highlightRule(page, index);
		if (field) await pickOption(page, rule.getByTestId('highlight-field'), field);
		if (operator) await pickOption(page, rule.getByTestId('highlight-operator'), operator);
		if (values.length === 0) return;
		await rule.getByRole('button', { name: /^Values/ }).click();
		for (const value of values) {
			await page.getByRole('menuitemcheckbox', { name: value, exact: true }).click();
		}
		await page.keyboard.press('Escape');
		await expect(page.getByRole('menu')).toHaveCount(0);
	}

	async function setMatch(page: Page, groupIndex: number, match: string): Promise<void> {
		await pickOption(
			page,
			highlightGroup(page, groupIndex).getByTestId('highlight-match').first(),
			match
		);
	}

	async function addRule(page: Page, groupIndex = 0): Promise<void> {
		await highlightGroup(page, groupIndex).getByTestId('highlight-add-rule').last().click();
	}

	async function addGroup(page: Page, groupIndex = 0): Promise<void> {
		await highlightGroup(page, groupIndex).getByTestId('highlight-add-group').last().click();
	}

	async function isFaded(page: Page, workerId: string): Promise<boolean> {
		return (await nodeFor(page, workerId).getAttribute('data-faded')) === 'true';
	}

	async function expectUnfaded(page: Page, seeded: Seeded, unfaded: string[]): Promise<void> {
		for (const name of workerNames) {
			const id = seeded.workerIds[name];
			await expect(nodeFor(page, id)).toHaveCount(1);
			await expect
				.poll(() => isFaded(page, id), { message: `${name} faded state` })
				.toBe(!unfaded.includes(name));
		}
	}

	async function expectNothingFaded(page: Page): Promise<void> {
		await expect(page.locator('button[data-node-id][data-faded]')).toHaveCount(0);
	}

	async function mapGeometry(page: Page) {
		return page.evaluate(() => {
			const root = document.querySelector('[data-testid="relationship-map-surface"]')!;
			const nodes = [...root.querySelectorAll<HTMLButtonElement>('button[data-node-id]')]
				.map((element) => ({
					id: element.dataset.nodeId ?? '',
					x: element.dataset.worldX ?? '',
					y: element.dataset.worldY ?? ''
				}))
				.sort((left, right) => left.id.localeCompare(right.id));
			const camera = {
				x: root.getAttribute('data-camera-x'),
				y: root.getAttribute('data-camera-y'),
				zoom: root.getAttribute('data-camera-zoom')
			};
			return { nodes, camera };
		});
	}

	test.use({ reducedMotion: 'reduce' });
	test('@product-gap-11 Department is one of Packing fades all but Alex and changes no drawing, selection or data', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		const writes = observeWrites(page);

		await openMapping(page);
		await selectOnMap(page, seeded.workerIds.Alex);
		const before = await settled(() => mapGeometry(page));

		await openHighlight(page);
		await setRule(page, 0, { field: 'Department', values: ['Packing'] });
		await closeHighlight(page);

		await expectUnfaded(page, seeded, ['Alex']);
		await expect(highlightKey(page)).toContainText('Highlighting 1 of 4 Workers');
		expect(await settled(() => mapGeometry(page))).toEqual(before);
		await expect(page.getByRole('region', { name: 'Worker details' })).toContainText('Alex');
		await expect(page.getByRole('button', { name: /^Alex, / })).toHaveAttribute(
			'aria-pressed',
			'true'
		);
		expect(writes).toEqual([]);
	});

	test('@product-gap-11 Workers who match all of these narrows to Blair, and match any of these widens to three', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);

		await openHighlight(page);
		await setRule(page, 0, { field: 'Department', values: ['Delivery'] });
		await addRule(page);
		await setRule(page, 1, { values: ['Spanish'] });
		await closeHighlight(page);
		await expectUnfaded(page, seeded, ['Blair']);

		await openHighlight(page);
		await setMatch(page, 0, 'any');
		await closeHighlight(page);
		await expectUnfaded(page, seeded, ['Blair', 'Casey', 'Drew']);
	});

	test('@product-gap-11 has all of English and Spanish leaves only the bilingual Worker, and all is not offered for Department', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);

		await openHighlight(page);
		await setRule(page, 0, { field: 'Department' });
		await highlightRule(page, 0).getByTestId('highlight-operator').click();
		await expect(page.getByRole('option')).toHaveText(['is one of', 'is none of']);
		await page.getByRole('option', { name: 'is one of', exact: true }).click();

		await setRule(page, 0, {
			field: 'Languages',
			operator: 'has all of',
			values: ['English', 'Spanish']
		});
		await closeHighlight(page);

		await expectUnfaded(page, seeded, ['Casey']);
	});

	test('@product-gap-11 has none of Spanish unfades the Workers who do not speak it', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);

		await openHighlight(page);
		await setRule(page, 0, { operator: 'has none of', values: ['Spanish'] });
		await closeHighlight(page);

		await expectUnfaded(page, seeded, ['Alex', 'Drew']);
	});

	test('@product-gap-11 a nested group evaluates inside a query that matches any of these', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);

		await openHighlight(page);
		await setMatch(page, 0, 'any');
		await setRule(page, 0, { field: 'Department', values: ['Packing'] });
		await addGroup(page);
		await setRule(page, 1, { field: 'Department', values: ['Delivery'] });
		await addRule(page, 1);
		await setRule(page, 2, { values: ['Spanish'] });
		await closeHighlight(page);

		await expectUnfaded(page, seeded, ['Alex', 'Blair']);
	});

	test('@product-gap-11 Clear highlight and Reset all each empty the query and restore every Worker', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);

		await openHighlight(page);
		await setRule(page, 0, { values: ['Spanish'] });
		await expectUnfaded(page, seeded, ['Blair', 'Casey']);
		await page.getByTestId('highlight-clear').click();
		await closeHighlight(page);
		await expectNothingFaded(page);
		await expect(highlightKey(page)).toHaveCount(0);
		await expect(page).not.toHaveURL(/[?&]hq=/);

		await openHighlight(page);
		await setRule(page, 0, { values: ['Spanish'] });
		await closeHighlight(page);
		await expectUnfaded(page, seeded, ['Blair', 'Casey']);
		await page.getByRole('button', { name: /^Filter/ }).click();
		await page.getByRole('button', { name: 'Reset all', exact: true }).click();
		await expectNothingFaded(page);
		await expect(highlightKey(page)).toHaveCount(0);
		await expect(page).not.toHaveURL(/[?&]hq=/);
	});

	test('@product-gap-11 a reload restores the query, a malformed query shows nothing, a legacy lang link fades as one clause', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		const errors: string[] = [];
		page.on('pageerror', (error) => errors.push(error.message));

		await openMapping(page);
		await openHighlight(page);
		await setRule(page, 0, { values: ['Spanish'] });
		await closeHighlight(page);
		await expectUnfaded(page, seeded, ['Blair', 'Casey']);

		await page.reload();
		await waitForMapReady(page, 15000);
		await expectUnfaded(page, seeded, ['Blair', 'Casey']);
		await expect(highlightKey(page)).toContainText('Highlighting 2 of 4 Workers');

		await openMapping(page, '?hq=not-json');
		await expectNothingFaded(page);
		await expect(highlightKey(page)).toHaveCount(0);

		await openMapping(page, `?lang=${seeded.languages.Spanish}`);
		await expectUnfaded(page, seeded, ['Blair', 'Casey']);

		await openHighlight(page);
		await setRule(page, 0, { values: ['English'] });
		await closeHighlight(page);
		await expect(page).toHaveURL(/[?&]hq=/);
		await expect(page).not.toHaveURL(/[?&]lang=/);
		await expectUnfaded(page, seeded, ['Alex', 'Blair', 'Casey']);

		expect(errors).toEqual([]);
	});

	test('@product-gap-11 deleting a Language prunes it from the query on the next load', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);
		await openMapping(page);
		await openHighlight(page);
		await setRule(page, 0, { values: ['Spanish'] });
		await closeHighlight(page);
		await expect(page).toHaveURL(/[?&]hq=/);
		const hq = new URL(page.url()).searchParams.get('hq');
		expect(hq).toBeTruthy();

		const listed = await call(request, 'listLanguages');
		const current = (await listed.json()) as { languages: { id: string }[] };
		const deleted = await call(
			request,
			'saveLanguages',
			current.languages.filter((language) => language.id !== seeded.languages.Spanish)
		);
		expect(deleted.ok(), await deleted.text()).toBeTruthy();

		await openMapping(page, `?hq=${encodeURIComponent(hq!)}`);
		await expectNothingFaded(page);
		await expect(highlightKey(page)).toHaveCount(0);
	});

	test('@product-gap-11 the map table marks the Workers the query matches and no others', async ({
		page,
		request
	}) => {
		await seedFixture(request);
		await openMapping(page);
		await expect(page.getByTestId('highlight-match-tag')).toHaveCount(0);

		await openHighlight(page);
		await setRule(page, 0, { values: ['Spanish'] });
		await closeHighlight(page);

		const row = (name: string) => page.locator('[data-map-table-row]').filter({ hasText: name });
		await expect(row('Blair').getByTestId('highlight-match-tag')).toHaveText('Matches highlight');
		await expect(row('Casey').getByTestId('highlight-match-tag')).toHaveText('Matches highlight');
		await expect(row('Alex').getByTestId('highlight-match-tag')).toHaveCount(0);
		await expect(row('Drew').getByTestId('highlight-match-tag')).toHaveCount(0);

		await expect(row('Casey')).toContainText('English, Spanish');
		await expect(row('Casey')).not.toContainText(' · highlighted');
	});

	test('@product-gap-11 hidden Workers are not drawn or counted, and Isolate counts only what is drawn', async ({
		page,
		request
	}) => {
		const seeded = await seedFixture(request);

		await openMapping(page, `?nolang=${seeded.languages.Spanish}&${spanishHq(seeded)}`);
		await expect(drawnNodes(page)).toHaveCount(3);
		await expect(page.getByRole('button', { name: /^Blair, / })).toHaveCount(0);
		await expect(highlightKey(page)).toContainText('Highlighting 1 of 3 Workers');

		await openMapping(page, `?${spanishHq(seeded)}`);
		await selectOnMap(page, seeded.workerIds.Drew);
		await page.getByRole('button', { name: 'Isolate' }).click();
		await expect(drawnNodes(page)).toHaveCount(1);
		await expect(highlightKey(page)).toContainText('Highlighting 0 of 1 Workers');
	});
});
