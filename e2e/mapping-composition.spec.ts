/**
 * Layout invariants on the Canvas 2D lab map surface across canonical worksite shapes.
 *
 * Verifies full node/tie/hull counts, non-overlapping worker & region labels inside bounds,
 * search result visibility clear of the dossier, hover/selection/filter/zoom/pan stability,
 * resize keeping a manually panned camera put, and absence of legacy SVG surface attributes.
 */
import type { Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapReady, waitForSceneReady } from './map.ts';
import { selectOnMap } from './person.ts';
import {
	populateWorksite,
	ringWorksite,
	cliquesWorksite,
	hubBundleWorksite,
	modularWorksite,
	sixGroupWorksite
} from './mapping-composition-worksite.ts';

test.use({ reducedMotion: 'reduce' });

const viewports = {
	wide: { width: 1600, height: 1000 },
	tall: { width: 1000, height: 1400 },
	floor: { width: 1024, height: 640 }
} as const;

type Rect = { left: number; top: number; right: number; bottom: number };

type SurfaceReading = {
	scene: string;
	solves: number;
	camera: { x: number; y: number; zoom: number; revision: number };
	nodeCount: number;
	tieCount: number;
	hullCount: number;
	subHullCount: number;
	canvasBox: Rect;
	usable: Rect;
	dots: { id: string; x: number; y: number }[];
	names: { id: string; text: string; box: Rect }[];
	regions: { key: string; depth: number; text: string; box: Rect }[];
	hasLegacySvg: boolean;
	hasObsoleteAttrs: boolean;
};

async function readSurface(page: Page): Promise<SurfaceReading> {
	return page.evaluate(async () => {
		await new Promise<void>((done) =>
			requestAnimationFrame(() => requestAnimationFrame(() => done()))
		);
		const surface = document.querySelector<HTMLElement>(
			'[data-testid="relationship-map-surface"]'
		)!;
		const rectOf = (el: Element): Rect => {
			const { left, top, right, bottom } = el.getBoundingClientRect();
			return { left, top, right, bottom };
		};
		const canvasBox = rectOf(surface);
		const strip = document.querySelector('[data-testid="mapping-control-strip"]');
		const stripBox = strip ? rectOf(strip) : undefined;
		const obsoleteAttrs = [
			'data-manual-revision',
			'data-manual-moves',
			'data-composition-report',
			'data-composition-published',
			'data-names-frozen'
		];
		return {
			scene: surface.dataset.sceneRevision ?? '',
			solves: Number(surface.dataset.layoutSolves ?? '0'),
			camera: {
				x: Number(surface.dataset.cameraX ?? '0'),
				y: Number(surface.dataset.cameraY ?? '0'),
				zoom: Number(surface.dataset.cameraZoom ?? '1'),
				revision: Number(surface.dataset.cameraRevision ?? '0')
			},
			nodeCount: Number(surface.dataset.nodeCount ?? '0'),
			tieCount: Number(surface.dataset.tieCount ?? '0'),
			hullCount: Number(surface.dataset.hullCount ?? '0'),
			subHullCount: Number(surface.dataset.subHullCount ?? '0'),
			canvasBox,
			usable: { ...canvasBox, top: Math.max(canvasBox.top, stripBox?.bottom ?? canvasBox.top) },
			dots: [...surface.querySelectorAll<HTMLButtonElement>('button[data-node-id]')]
				.map((button) => ({
					id: button.dataset.nodeId ?? '',
					x: Number(button.dataset.worldX ?? '0'),
					y: Number(button.dataset.worldY ?? '0')
				}))
				.sort((a, b) => a.id.localeCompare(b.id)),
			names: [...surface.querySelectorAll<HTMLSpanElement>('span[data-node-label]')].map((el) => ({
				id: el.dataset.nodeLabel ?? '',
				text: el.textContent?.trim() ?? '',
				box: rectOf(el)
			})),
			regions: [...surface.querySelectorAll<HTMLSpanElement>('span[data-region-label]')].map(
				(el) => ({
					key: el.dataset.regionLabel ?? '',
					depth: Number(el.dataset.hullDepth ?? '0'),
					text: el.textContent?.trim() ?? '',
					box: rectOf(el)
				})
			),
			hasLegacySvg:
				surface.querySelector('svg') !== null ||
				surface.querySelector('[data-testid="relationship-map-layer"]') !== null,
			hasObsoleteAttrs: obsoleteAttrs.some((attr) => surface.hasAttribute(attr))
		};
	});
}

function overlaps(a: Rect, b: Rect, tolerance = 1): boolean {
	return (
		Math.min(a.right, b.right) - Math.max(a.left, b.left) > tolerance &&
		Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > tolerance
	);
}

function findOverlaps(items: { text: string; box: Rect }[]): string[] {
	const found: string[] = [];
	for (let i = 0; i < items.length; i += 1) {
		for (let j = i + 1; j < items.length; j += 1) {
			if (overlaps(items[i].box, items[j].box)) {
				found.push(`${items[i].text} / ${items[j].text}`);
			}
		}
	}
	return found;
}

function clippedLabels(reading: SurfaceReading, tolerance = 1): string[] {
	const { usable } = reading;
	return [...reading.names, ...reading.regions].flatMap(({ text, box }) => {
		const outside =
			box.left < usable.left - tolerance ||
			box.right > usable.right + tolerance ||
			box.top < usable.top - tolerance ||
			box.bottom > usable.bottom + tolerance;
		return outside ? [text] : [];
	});
}

async function openMapping(
	page: Page,
	size: { width: number; height: number },
	departmentId: string | undefined,
	roleId?: string
) {
	await page.setViewportSize(size);
	await page.goto(
		departmentId ? `/mapping?group=${departmentId}${roleId ? `&sub=${roleId}` : ''}` : '/mapping'
	);
	await waitForMapReady(page);
	await waitForSceneReady(page);
	await page.evaluate(() => document.fonts.ready.then(() => undefined));
}

async function openSixGroups(
	page: Page,
	request: Parameters<typeof populateWorksite>[0],
	size: { width: number; height: number } = viewports.wide
) {
	const worksite = sixGroupWorksite();
	const populated = await populateWorksite(request, worksite);
	await openMapping(page, size, populated.attributeIds.get('Department'));
	return { worksite, populated, department: populated.attributeIds.get('Department')! };
}

function expectWorldHeld(
	before: SurfaceReading['dots'],
	after: SurfaceReading['dots'],
	subsetOnly = false
) {
	const afterById = new Map(after.map((dot) => [dot.id, dot]));
	if (!subsetOnly) expect(after.length).toBe(before.length);
	for (const dot of before) {
		const next = afterById.get(dot.id);
		if (subsetOnly && !next) continue;
		expect(next, `worker ${dot.id} still present`).toBeDefined();
		expect(next!.x, `worker ${dot.id} world x`).toBeCloseTo(dot.x, 3);
		expect(next!.y, `worker ${dot.id} world y`).toBeCloseTo(dot.y, 3);
	}
}

const fixtures = [
	{ slug: 'six-group', worksite: sixGroupWorksite(), nested: false },
	{ slug: 'ring', worksite: ringWorksite(), nested: false },
	{ slug: 'ring-nested', worksite: ringWorksite(), nested: true },
	{ slug: 'ring-free', worksite: ringWorksite(), nested: false, ungrouped: true },
	{ slug: 'cliques-free', worksite: cliquesWorksite(), nested: false, ungrouped: true },
	{ slug: 'modular-free', worksite: modularWorksite(), nested: false, ungrouped: true }
] as const;

for (const fixture of fixtures) {
	const { slug, worksite, nested } = fixture;
	const ungrouped = 'ungrouped' in fixture;
	test(`${slug} renders a complete network across window shapes`, async ({ page, request }) => {
		test.setTimeout(180_000);
		const populated = await populateWorksite(request, worksite);

		for (const [aspect, size] of Object.entries(viewports)) {
			await openMapping(
				page,
				size,
				ungrouped ? undefined : populated.attributeIds.get('Department'),
				nested ? populated.attributeIds.get('Role') : undefined
			);
			const reading = await settled(() => readSurface(page));
			const label = `${slug} ${aspect}`;
			expect(reading.hasLegacySvg, `${label} has no legacy SVG`).toBe(false);
			expect(reading.hasObsoleteAttrs, `${label} has no obsolete surface attributes`).toBe(false);
			expect(reading.nodeCount, `${label} node count`).toBe(worksite.workers.length);
			expect(reading.dots, `${label} overlay buttons`).toHaveLength(worksite.workers.length);
			expect(reading.tieCount, `${label} tie count`).toBe(worksite.relationships.length);
			if (!ungrouped) {
				expect(reading.hullCount, `${label} top-level hulls`).toBeGreaterThan(0);
				expect(reading.regions.length, `${label} region headings`).toBeGreaterThan(0);
			}
			if (nested) {
				expect(reading.subHullCount, `${label} nested sub-hulls`).toBeGreaterThan(0);
				if (aspect !== 'floor') {
					expect(
						reading.regions.some((region) => region.depth === 1),
						`${label} nested region headings`
					).toBe(true);
				}
			}
			expect(reading.names.length, `${label} names visible at fit`).toBeGreaterThan(0);
			expect(findOverlaps([...reading.regions, ...reading.names]), `${label} overlaps`).toEqual([]);
			expect(clippedLabels(reading), `${label} clipped labels`).toEqual([]);
		}
	});
}

for (const width of [900, 1280]) {
	test(`a small network identifies every Worker and keeps a search result in view at ${width}px`, async ({
		page,
		request
	}) => {
		const names = ['Ada', 'Bo', 'Cy', 'Fio', 'Gus', 'Hana', 'Eli', 'Jules'];
		const { ids } = await populateWorksite(request, {
			attributes: [],
			workers: names.map((name) => ({ name, attributes: {} })),
			relationships: names.slice(1).map((_, i) => [0, i + 1])
		});
		await openMapping(page, { width, height: 740 }, undefined);
		const reading = await settled(() => readSurface(page));
		expect(reading.names.map((n) => n.id).sort()).toEqual([...ids].sort());
		expect(clippedLabels(reading)).toEqual([]);
		expect(findOverlaps(reading.names)).toEqual([]);

		// Select the far-right worker via search so it is tested against the dossier.
		const wanted = reading.dots.reduce((a, b) => (a.x > b.x ? a : b));
		const name = names[ids.indexOf(wanted.id)];
		await page.getByRole('searchbox', { name: 'Find a worker' }).fill(name);
		await page.locator(`[data-search-result="${wanted.id}"]`).click();
		const details = page.getByRole('region', { name: 'Worker details' });
		await expect(details.getByRole('heading')).toHaveText(name);
		await waitForSceneReady(page);
		const dot = page.locator(`button[data-node-id="${wanted.id}"]`).first();
		const found = (await dot.boundingBox())!;
		const card = (await details.boundingBox())!;
		expect(
			found.x + found.width <= card.x || found.y + found.height <= card.y,
			'the selected Worker stands clear of the dossier'
		).toBe(true);
	});
}

test('selection, hover, search, panning and zooming leave world positions and ties alone', async ({
	page,
	request
}) => {
	const { populated } = await openSixGroups(page, request);
	const before = await settled(() => readSurface(page));
	const unlabelled = before.dots.find((dot) => !before.names.some((name) => name.id === dot.id))!;

	await page.locator(`button[data-node-id="${unlabelled.id}"]`).first().click();
	await expect(page.getByRole('region', { name: 'Worker details' })).toBeVisible();
	const selected = await settled(() => readSurface(page));
	expectWorldHeld(before.dots, selected.dots);
	expect(selected.tieCount).toBe(before.tieCount);
	expect(selected.names.some((name) => name.id === unlabelled.id)).toBe(true);

	await page.getByRole('searchbox', { name: 'Find a worker' }).fill('Ames');
	await page.getByRole('searchbox', { name: 'Find a worker' }).fill('');
	await page.getByRole('button', { name: /^Zoom in/i }).click();
	await page.getByTestId('relationship-map-surface').focus();
	await page.keyboard.press('ArrowRight');
	await waitForSceneReady(page);
	const moved = await settled(() => readSurface(page));
	expectWorldHeld(before.dots, moved.dots);
	expect(moved.tieCount).toBe(before.tieCount);

	await page.keyboard.press('Escape');
	expect(populated.ids).toContain(unlabelled.id);
});

test('hovering a Worker names it without opening its card or moving world positions', async ({
	page,
	request
}) => {
	await openSixGroups(page, request);
	const before = await settled(() => readSurface(page));
	const unlabelled = before.dots.find((dot) => !before.names.some((name) => name.id === dot.id))!;
	const button = page.locator(`button[data-node-id="${unlabelled.id}"]`).first();
	await button.hover();
	await expect(page.locator(`span[data-node-label="${unlabelled.id}"]`)).toBeVisible();
	await expect(page).not.toHaveURL(/sel=/);
	await expect(page.getByRole('region', { name: 'Worker details' })).toHaveCount(0);
	const hovered = await settled(() => readSurface(page));
	expectWorldHeld(before.dots, hovered.dots);
	expect(hovered.tieCount).toBe(before.tieCount);
});

test('Isolate narrows the network and restores the exact world positions on exit', async ({
	page,
	request
}) => {
	const { populated } = await openSixGroups(page, request);
	const before = await settled(() => readSurface(page));
	await selectOnMap(page, populated.ids[0]);
	const isolate = page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate' });
	await isolate.click();
	await expect(isolate).toHaveAttribute('aria-pressed', 'true');
	await waitForSceneReady(page);
	const isolated = await settled(() => readSurface(page));
	expect(isolated.nodeCount).toBeLessThan(before.nodeCount);
	expectWorldHeld(before.dots, isolated.dots, true);

	await isolate.click();
	await expect(isolate).toHaveAttribute('aria-pressed', 'false');
	await waitForSceneReady(page);
	const restored = await settled(() => readSurface(page));
	expectWorldHeld(before.dots, restored.dots);
	expect(restored.tieCount).toBe(before.tieCount);
});

test('filtering leaves surviving workers at the same world coordinates', async ({
	page,
	request
}) => {
	await populateWorksite(request, ringWorksite());
	await openMapping(page, viewports.wide, undefined);
	const before = await settled(() => readSurface(page));

	await page.getByRole('button', { name: /^Filter/ }).click();
	const panel = page.locator('#map-filter-panel');
	await expect(panel).toBeVisible();
	await panel.getByRole('button', { name: /^Department/ }).click();
	await page.getByRole('menuitemcheckbox', { name: 'D1', exact: true }).click();
	await page.getByRole('button', { name: /^Filter/ }).click();
	await expect(panel).toBeHidden();
	await waitForSceneReady(page);

	const filtered = await settled(() => readSurface(page));
	expect(filtered.nodeCount).toBeLessThan(before.nodeCount);
	expect(filtered.names.length).toBeGreaterThan(0);
	expectWorldHeld(before.dots, filtered.dots, true);
});

test('reaches the same final world coordinates with motion allowed as with reduced motion', async ({
	page,
	request
}) => {
	const { populated } = await openSixGroups(page, request);
	const reduced = await settled(() => readSurface(page));
	await page.emulateMedia({ reducedMotion: 'no-preference' });
	await openMapping(page, viewports.wide, populated.attributeIds.get('Department'));
	const animated = await settled(() => readSurface(page));
	expectWorldHeld(reduced.dots, animated.dots);
	expect(animated.tieCount).toBe(reduced.tieCount);
});

test('Free reaches the same world layout with motion allowed as with reduced motion', async ({
	page,
	request
}) => {
	await populateWorksite(request, hubBundleWorksite());
	await openMapping(page, viewports.wide, undefined);
	const reduced = await settled(() => readSurface(page));
	await page.emulateMedia({ reducedMotion: 'no-preference' });
	await openMapping(page, viewports.wide, undefined);
	const animated = await settled(() => readSurface(page));
	expectWorldHeld(reduced.dots, animated.dots);
	expect(animated.tieCount).toBe(reduced.tieCount);
});

test('resize after a manual pan keeps the camera put and preserves world positions', async ({
	page,
	request
}) => {
	await openSixGroups(page, request);
	const before = await settled(() => readSurface(page));

	await page.getByTestId('relationship-map-surface').focus();
	await page.keyboard.press('ArrowRight');
	await page.keyboard.press('ArrowDown');
	await waitForSceneReady(page);
	const panned = await settled(() => readSurface(page));
	expect(panned.camera.x).not.toBeCloseTo(before.camera.x, 1);

	await page.setViewportSize({ width: 1200, height: 800 });
	await waitForSceneReady(page);
	const resized = await settled(() => readSurface(page));
	expect(resized.camera.x).toBeCloseTo(panned.camera.x, 2);
	expect(resized.camera.y).toBeCloseTo(panned.camera.y, 2);
	expect(resized.camera.zoom).toBeCloseTo(panned.camera.zoom, 3);
	expectWorldHeld(before.dots, resized.dots);
});
