import captured from './fixtures/mapping-subgrouping-small-canvas.json' with { type: 'json' };
import type { Page } from '@playwright/test';
import { appReady } from './page-ready.ts';
import { populateWorksite, ringWorksite } from './mapping-composition-worksite.ts';
import { settled, waitForMapInteraction, waitForMapReady, waitForSceneReady } from './map.ts';
import { clippedNames, readNames } from './mapping-name-framing.ts';
import { clippedContent, expect, scrollableOverflow, test as base } from './fixtures.ts';
import { ownedShim } from './owned-shim.ts';
import {
	densityCases,
	gridReport,
	workersMinFloorRem,
	workersNameRem,
	seedManyCategories,
	seedWorkers,
	seedWideWorkers,
	wideWorkersMinFloorRem,
	wideWorkerName,
	widthOf
} from './workers-table-grid.ts';
import { call, onCall } from './calls.ts';

// Density is an installation-wide setting that these tests write, so each Playwright worker has
// a server and database of its own.
const test = base.extend<object, { ownServer: string }>({
	ownServer: [
		async ({ playwright }, use) => {
			const shim = await ownedShim(playwright.request);
			try {
				await shim.start();
				await use(shim.url);
			} finally {
				await shim.dispose();
			}
		},
		{ scope: 'worker' }
	],
	baseURL: ({ ownServer }, use) => use(ownServer)
});
test.use({ splash: 'hold' });

/** The camera's revision counter: it moves on every camera change, so a test can wait for one. */
async function cameraRevision(page: Page): Promise<number> {
	return Number(
		await page.getByTestId('relationship-map-surface').getAttribute('data-camera-revision')
	);
}

const sizes = [
	{ width: 1024, height: 640 },
	{ width: 1280, height: 800 },
	{ width: 1920, height: 1080 }
] as const;

const densities = [
	{ name: 'Compact', value: 'compact', rootFont: '15px' },
	{ name: 'Comfortable', value: 'comfortable', rootFont: '17px' }
] as const;

// Standard density is covered by the regular no-scroll spec; this suite
// covers the two settings that rescale the rem base.
for (const density of densities) {
	test(`the no-scroll guarantee holds in ${density.name} density`, async ({ page, request }) => {
		// Overview plus both Mapping schemes over three viewports no longer fit
		// the default budget once the dashboard renders: allow a full minute.
		test.setTimeout(60_000);
		const saved = await call(request, 'saveSettings', { density: density.value });
		expect(saved.ok()).toBeTruthy();

		// The 40 Category values double as the Mapping dataset; a second
		// attribute seed would replace this one wholesale.
		await seedManyCategories(request);

		for (const size of sizes) {
			await page.setViewportSize(size);
			await page.goto('/overview');
			await appReady(page);
			await expect(page.locator('html')).toHaveCSS('font-size', density.rootFont);
			await expect(page.getByRole('region', { name: 'Overall support' })).toBeVisible();
			await expect(page.getByRole('region', { name: 'Agitations' })).toBeVisible();
			await expect(page.getByRole('region', { name: /^By / })).toBeVisible();
			expect(await scrollableOverflow(page)).toBe(0);
			expect(await clippedContent(page)).toEqual([]);

			// The paged By reading must hold a complete visible row and keep a
			// stable height as the viewport changes. Off-page rows are inert.
			if (size.width === 1024 || size.width === 1280) {
				const region = page.locator('[data-breakdown-rows]');
				const firstRow = region.locator('[data-group-row]:not([inert])').first();
				const regionHeight = await region.evaluate((el) => el.clientHeight);
				const rowHeight = await firstRow.evaluate((el) =>
					el instanceof HTMLElement ? el.offsetHeight : 0
				);
				expect(
					regionHeight,
					'page holds a whole reading row in ' + density.name + ' at ' + size.width + 'px'
				).toBeGreaterThanOrEqual(rowHeight);

				const samples: number[] = [];
				for (let sample = 0; sample < 5; sample += 1) {
					samples.push(await region.evaluate((el) => el.clientHeight));
					// Deliberate: sample over time to prove the height holds still.
					if (sample < 4) await page.waitForTimeout(200);
				}
				expect(
					new Set(samples).size,
					'reading page height is stable in ' + density.name + ' at ' + size.width + 'px'
				).toBe(1);
			}

			for (const colorScheme of ['light', 'dark'] as const) {
				await page.emulateMedia({ colorScheme });
				await page.goto('/mapping');
				await appReady(page);
				await waitForSceneReady(page);
				expect(await scrollableOverflow(page)).toBe(0);
				expect(await clippedContent(page)).toEqual([]);
				const reading = await readNames(page);
				expect(reading.names.length, `${density.name} ${colorScheme} names`).toBeGreaterThan(0);
				expect(clippedNames(reading), `${density.name} ${colorScheme} names`).toEqual([]);
			}
		}
	});
}

// The Workers table's own layout at each density. It lives here rather than in the
// regular suite because density is an installation-wide setting and this suite
// is the one that owns writing it: a second writer running beside the regular
// specs moves the root font under whatever they are measuring.
test('the Workers table keeps its allocation, its row floor and its header type in every density', async ({
	page,
	request
}) => {
	await seedWorkers(request);

	const typography = (locator: ReturnType<typeof page.getByRole>) =>
		locator.evaluate((element) => {
			const style = getComputedStyle(element);
			return {
				family: style.fontFamily,
				size: style.fontSize,
				weight: style.fontWeight,
				transform: style.textTransform,
				spacing: style.letterSpacing
			};
		});

	for (const density of densityCases) {
		const saved = await call(request, 'saveSettings', { density: density.value });
		expect(saved.ok(), await saved.text()).toBeTruthy();

		for (const width of [1024, 1280, 1440]) {
			await page.setViewportSize({ width, height: 900 });
			await page.goto('/workers');
			await appReady(page);
			await expect(page.locator('html')).toHaveCSS('font-size', density.rootFont);

			const report = await gridReport(page);
			expect(await clippedContent(page), `hidden content in ${density.name} at ${width}px`).toEqual(
				[]
			);

			// Whether the grid scrolls sideways depends on the 20rem record rail beside it; what must hold is that only the scrollport scrolls, never the document.
			expect(report.documentOverflowX, `document scroll in ${density.name} at ${width}px`).toBe(
				false
			);
			expect(
				report.tableScrollWidth,
				`column floor in ${density.name} at ${width}px`
			).toBeGreaterThanOrEqual(workersMinFloorRem() * report.rootFont - 1);

			// A row is never shorter than its density's one-line metric. Above it a
			// value has wrapped rather than been cut — the approved policy, which
			// replaced the older promise that every seeded row stayed on one line.
			expect(
				Math.min(...report.rowHeights),
				`row floor in ${density.name} at ${width}px`
			).toBeGreaterThanOrEqual(density.line);
			// Name is pinned to its longest name (--workers-table-name-w), at every width and density here.
			expect(widthOf(report, 'Name'), `Name holds in ${density.name} at ${width}px`).toBe(
				workersNameRem() * report.rootFont
			);

			// A sortable header and a fixed one stay the same type at this density.
			const sortable = await typography(
				page
					.getByRole('columnheader', { name: 'Name' })
					.getByRole('button', { name: 'Name', exact: true })
			);
			const fixed = await typography(page.getByRole('columnheader', { name: 'Assessment' }));
			expect(sortable, `header type in ${density.name} at ${width}px`).toEqual(fixed);
		}
	}

	// Hand the installation-wide setting back for the rest of the suite.
	const restored = await call(request, 'saveSettings', { density: 'standard' });
	expect(restored.ok(), await restored.text()).toBeTruthy();
});

// The same scroll floor under a twelve-Attribute Workers table (wideWorkersMinFloorRem in workers-table-grid.ts). It outgrows every frame here, so the scrollport always scrolls sideways and the document never does.
test('the wide floor holds per density with a twelve-attribute Workers table', async ({
	page,
	request
}) => {
	await seedWideWorkers(request);
	await page.goto('/workers');
	await appReady(page);
	// The wide fixture repeats first and last names, so the row is named by its
	// whole unique Name cell rather than by a two-word prefix.
	await expect(
		page.getByRole('row').filter({
			has: page.getByRole('gridcell', {
				name: `Name for ${wideWorkerName(0)}: ${wideWorkerName(0)}`,
				exact: true
			})
		})
	).toBeVisible();

	for (const density of densityCases) {
		const saved = await call(request, 'saveSettings', { density: density.value });
		expect(saved.ok(), await saved.text()).toBeTruthy();

		for (const width of [1024, 1280, 1440]) {
			await page.setViewportSize({ width, height: 900 });
			await page.goto('/workers');
			await appReady(page);
			await expect(page.locator('html')).toHaveCSS('font-size', density.rootFont);

			const report = await gridReport(page);
			expect(
				report.tableScrollWidth,
				`wide floor in ${density.name} at ${width}px`
			).toBeGreaterThanOrEqual(wideWorkersMinFloorRem() * report.rootFont - 1);
			expect(report.overflowX, `sideways scroll in ${density.name} at ${width}px`).toBe(true);
			expect(report.documentOverflowX, `document scroll in ${density.name} at ${width}px`).toBe(
				false
			);
		}
	}

	// Hand the installation-wide setting back for the rest of the suite.
	const restored = await call(request, 'saveSettings', { density: 'standard' });
	expect(restored.ok(), await restored.text()).toBeTruthy();
});

type Edges = { count: number; left: number; top: number; right: number; bottom: number } | null;

/** How far each kind of drawing extends past the map surface, in screen pixels. */
async function overflow(page: Page) {
	return page.evaluate(() => {
		const surface = document.querySelector<HTMLElement>(
			'[data-testid="relationship-map-surface"]'
		)!;
		const s = surface.getBoundingClientRect();
		const boxOverflow = (
			boxes: { left: number; top: number; right: number; bottom: number }[]
		): Edges => {
			if (!boxes.length) return null;
			return {
				count: boxes.length,
				left: Math.max(0, s.left - Math.min(...boxes.map((b) => b.left))),
				top: Math.max(0, s.top - Math.min(...boxes.map((b) => b.top))),
				right: Math.max(0, Math.max(...boxes.map((b) => b.right)) - s.right),
				bottom: Math.max(0, Math.max(...boxes.map((b) => b.bottom)) - s.bottom)
			};
		};
		const past = (selector: string): Edges =>
			boxOverflow(
				[...surface.querySelectorAll(selector)]
					.map((element) => element.getBoundingClientRect())
					.filter((box) => box.width || box.height)
			);
		const rawBounds = surface.getAttribute('data-scene-bounds');
		const parsedBounds = rawBounds ? (JSON.parse(rawBounds) as unknown) : null;
		const camX = Number(surface.getAttribute('data-camera-x') ?? '0');
		const camY = Number(surface.getAttribute('data-camera-y') ?? '0');
		const zoom = Number(surface.getAttribute('data-camera-zoom') ?? '1');
		const hullCount = Number(surface.getAttribute('data-hull-count') ?? '0');
		let regions: Edges = null;
		if (
			hullCount > 0 &&
			Array.isArray(parsedBounds) &&
			parsedBounds.length === 4 &&
			parsedBounds.every(
				(value): value is number => typeof value === 'number' && Number.isFinite(value)
			)
		) {
			const [minX, minY, maxX, maxY] = parsedBounds as [number, number, number, number];
			regions = boxOverflow([
				{
					left: s.left + s.width / 2 + (minX - camX) * zoom,
					top: s.top + s.height / 2 + (minY - camY) * zoom,
					right: s.left + s.width / 2 + (maxX - camX) * zoom,
					bottom: s.top + s.height / 2 + (maxY - camY) * zoom
				}
			]);
		}
		const dots = boxOverflow(
			[...surface.querySelectorAll<HTMLButtonElement>('button[data-node-id]')].map((button) => {
				const b = button.getBoundingClientRect();
				const cx = b.left + b.width / 2;
				const cy = b.top + b.height / 2;
				return { left: cx, top: cy, right: cx, bottom: cy };
			})
		);
		return {
			regions,
			headings: past('span[data-region-label]'),
			dots
		};
	});
}

function expectInside(reading: Awaited<ReturnType<typeof overflow>>, tag: string) {
	for (const [kind, edges] of Object.entries(reading)) {
		expect.soft(edges, `${tag} ${kind} drawn`).not.toBeNull();
		if (!edges) continue;
		for (const side of ['left', 'top', 'right', 'bottom'] as const)
			expect.soft(edges[side], `${tag} ${kind} past the surface ${side}`).toBeLessThanOrEqual(1);
	}
}

// Replayed from a captured dataset so the arrangement is fixed; the density is the global
// setting, written like the tests above and restored after each case.
for (const density of densityCases) {
	test(`Mapping Sub-grouping fits a 1024x640 canvas whole at ${density.name} density, and Reset returns to that frame`, async ({
		page,
		request
	}) => {
		const { dataset, urls } = captured;
		await onCall(page, 'loadDataset', (route) =>
			route.fulfill({
				json: {
					value: { ...dataset, settings: { ...dataset.settings, density: density.value } },
					edit: null
				}
			})
		);
		// The first paint of a returning organizer already has the saved density (the app
		// caches it, src/app.html), so the map is measured once at its final root size.
		await page.addInitScript((value) => {
			localStorage.setItem('wobble.appearance', JSON.stringify({ density: value }));
		}, density.value);
		await page.setViewportSize({ width: 1024, height: 640 });
		await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
		try {
			const saved = await call(request, 'saveSettings', { density: density.value });
			expect(saved.ok(), await saved.text()).toBeTruthy();
			await page.goto(urls['Sub-grouping']);
			await waitForMapInteraction(page);
			await page.evaluate(() => document.fonts.ready.then(() => undefined));
			await waitForSceneReady(page);
			await expect(page.locator('html')).toHaveCSS('font-size', density.rootFont);

			const initial = await settled(() => readNames(page));
			const tag = `${density.name} initial`;

			expect(initial.names.length, `${tag} names`).toBeGreaterThan(0);
			expect(clippedNames(initial), `${tag} names clipped`).toEqual([]);
			expectInside(await overflow(page), tag);

			await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
			const beforeReset = await cameraRevision(page);
			await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
			await waitForSceneReady(page, { cameraAfter: beforeReset });
			const reset = await settled(() => readNames(page));
			expect(Math.abs(reset.scale / initial.scale - 1), `${density.name} reset scale`).toBeLessThan(
				0.005
			);

			expect(clippedNames(reset), `${density.name} reset names clipped`).toEqual([]);
			expectInside(await overflow(page), `${density.name} reset`);
		} finally {
			const restored = await call(request, 'saveSettings', { density: 'standard' });
			expect(restored.ok(), await restored.text()).toBeTruthy();
		}
	});
}

/** A legend can receive a click meant for an unlabelled Worker even when all names fit. */
async function coveredDots(page: Page) {
	return page.getByTestId('relationship-map-surface').evaluate((surface) => {
		const hits = [...surface.querySelectorAll<HTMLButtonElement>('button[data-node-id]')];
		const keys = ['mapping-bottom-bar', 'mapping-dot-key'].map((id) =>
			document.querySelector(`[data-testid="${id}"]`)!.getBoundingClientRect()
		);
		return hits.flatMap((hit) => {
			const bounds = hit.getBoundingClientRect();
			const x = bounds.left + bounds.width / 2;
			const y = bounds.top + bounds.height / 2;
			return keys.some((key) => key.left <= x && x <= key.right && key.top <= y && y <= key.bottom)
				? [hit.dataset.nodeId]
				: [];
		});
	});
}

// Reset zoom must put a Free map back on the framing it first settled on. The first framing
// fits the resting names clear of the canvas edge and the floating keys; any other pan stands a
// name, which keeps its offset from its dot on screen, where nothing placed it clear (#190).
// Whether the first framing had to step down for a name depends on the canvas and the Workers'
// ids, so several canvas sizes are tried.
// One test for each height, so that no single test is much longer than the others.
for (const height of [520, 600, 680, 760]) {
	test(`Reset zoom returns a Free map to the framing it first settled on, ${height}px tall`, async ({
		page,
		request
	}) => {
		test.setTimeout(300_000);
		await populateWorksite(request, ringWorksite());
		await page.addInitScript(() => localStorage.removeItem('wobble.appearance'));
		await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
		const saved = await call(request, 'saveSettings', { density: 'standard' });
		expect(saved.ok(), await saved.text()).toBeTruthy();
		const canvases = [1024, 1100, 1180, 1280, 1366, 1440].map((width) => ({ width, height }));
		for (const size of canvases) {
			const tag = `${size.width}x${size.height}`;
			await page.setViewportSize(size);
			await page.goto('/mapping');
			await waitForMapReady(page);
			await page.evaluate(() => document.fonts.ready.then(() => undefined));
			await waitForSceneReady(page);
			const initial = await settled(() => readNames(page));
			expect(await coveredDots(page), tag + ' dots at first fit').toEqual([]);
			const beforeZoom = await cameraRevision(page);
			await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
			await waitForSceneReady(page, { cameraAfter: beforeZoom });
			const beforeReset = await cameraRevision(page);
			await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
			await waitForSceneReady(page, { cameraAfter: beforeReset });
			const reset = await settled(() => readNames(page));
			expect(reset.camera, `${tag} reset camera`).toBe(initial.camera);
			expect(await coveredDots(page), tag + ' dots after reset').toEqual([]);
			expect(clippedNames(reset), `${tag} names after reset`).toEqual([]);
		}
	});
}

// The first layout is captured once, so a fresh load (no cached appearance) must capture it
// at the saved density, and the floating keys must keep their size at every zoom: every
// resting name must stand clear of the keys as they are drawn.
for (const density of densityCases) {
	test(`Mapping keeps resting names clear of a fixed dot-size key on a fresh load at ${density.name} density`, async ({
		page,
		request
	}) => {
		test.setTimeout(300_000);
		const populated = await populateWorksite(request, ringWorksite());
		const group = populated.attributeIds.get('Department');
		const sub = populated.attributeIds.get('Role');
		const urls = {
			Free: '/mapping',
			Grouped: `/mapping?group=${group}`,
			'Sub-grouping': `/mapping?group=${group}&sub=${sub}`
		};
		await page.addInitScript(() => localStorage.removeItem('wobble.appearance'));
		await page.setViewportSize({ width: 1024, height: 640 });
		await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
		const surface = page.getByTestId('relationship-map-surface');
		const dotKey = page.getByTestId('mapping-dot-key');
		try {
			const saved = await call(request, 'saveSettings', { density: density.value });
			expect(saved.ok(), await saved.text()).toBeTruthy();
			for (const [reading, url] of Object.entries(urls)) {
				for (let load = 0; load < 3; load += 1) {
					await page.goto(url);
					await waitForMapReady(page);
					await page.evaluate(() => document.fonts.ready.then(() => undefined));
					await waitForSceneReady(page);
					await expect(page.locator('html')).toHaveCSS('font-size', density.rootFont);
					const tag = `${reading} ${density.value} load ${load}`;
					const initial = await settled(() => readNames(page));
					if (reading === 'Free') expect(await coveredDots(page), tag + ' dots').toEqual([]);
					expect(initial.names.length, `${tag} names`).toBeGreaterThan(0);
					// A rare failure reports the active scene and solver state alongside the clipped names.
					const sceneState = clippedNames(initial).length
						? await surface.evaluate((element) => ({
								scene: element.getAttribute('data-scene-revision'),
								solverStatus: element.getAttribute('data-solver-status'),
								solverWinner: element.getAttribute('data-solver-winner'),
								zoom: element.getAttribute('data-camera-zoom'),
								framedZoom: element.getAttribute('data-camera-framed-zoom'),
								hullCount: element.getAttribute('data-hull-count'),
								nodeCount: element.getAttribute('data-node-count')
							}))
						: undefined;
					expect(
						clippedNames(initial),
						`${tag} initial ${JSON.stringify({ chrome: initial.chrome, usable: initial.usable, layoutCanvas: initial.layoutCanvas, sceneState, names: initial.names.filter((n) => clippedNames({ ...initial, names: [n] }).length) })}`
					).toEqual([]);
					const keyAtRest = (await dotKey.boundingBox())!;
					const beforeZoom = await cameraRevision(page);
					await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
					await waitForSceneReady(page, { cameraAfter: beforeZoom });
					await settled(() => readNames(page));
					const keyZoomed = (await dotKey.boundingBox())!;
					for (const side of ['x', 'y', 'width', 'height'] as const)
						expect(
							Math.abs(keyZoomed[side] - keyAtRest[side]),
							`${tag} dot-size key ${side} ${JSON.stringify({ keyAtRest, keyZoomed })}`
						).toBeLessThanOrEqual(1);
					const beforeReset = await cameraRevision(page);
					await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
					await waitForSceneReady(page, { cameraAfter: beforeReset });
					const reset = await settled(() => readNames(page));
					expect(
						clippedNames(reset),
						`${tag} reset ${JSON.stringify({ chrome: reset.chrome, usable: reset.usable, initialCamera: initial.camera, resetCamera: reset.camera })}`
					).toEqual([]);
					// Reset is the framing the map first settled on, not another one (#190).
					expect(reset.camera, `${tag} reset camera`).toBe(initial.camera);
				}
			}
		} finally {
			const restored = await call(request, 'saveSettings', { density: 'standard' });
			expect(restored.ok(), await restored.text()).toBeTruthy();
		}
	});
}

// The floating keys can be measured a few pixels late on a fresh load. A map that framed itself
// with the early size must frame itself again, or Reset lands somewhere else (#768).
test('Mapping reframes when a floating key is measured late', async ({ page, request }) => {
	const populated = await populateWorksite(request, ringWorksite());
	await page.addInitScript(() => {
		localStorage.removeItem('wobble.appearance');
		const Observer = window.ResizeObserver;
		window.ResizeObserver = class extends Observer {
			constructor(callback: ResizeObserverCallback) {
				super((entries, observer) => {
					const late = entries.some(
						(entry) => (entry.target as HTMLElement).dataset.testid === 'mapping-dot-key'
					);
					if (late) setTimeout(() => callback(entries, observer), 1000);
					else callback(entries, observer);
				});
			}
		};
	});
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'reduce' });
	try {
		const saved = await call(request, 'saveSettings', { density: 'compact' });
		expect(saved.ok(), await saved.text()).toBeTruthy();
		await page.goto(`/mapping?group=${populated.attributeIds.get('Department')}`);
		await waitForMapReady(page);
		await waitForSceneReady(page);
		// Outlast the delayed measurement before reading the framing.
		await page.waitForTimeout(1500);
		const initial = await settled(() => readNames(page));
		const beforeReset = await cameraRevision(page);
		await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
		await waitForSceneReady(page, { cameraAfter: beforeReset });
		expect((await settled(() => readNames(page))).camera).toBe(initial.camera);
	} finally {
		const restored = await call(request, 'saveSettings', { density: 'standard' });
		expect(restored.ok(), await restored.text()).toBeTruthy();
	}
});
