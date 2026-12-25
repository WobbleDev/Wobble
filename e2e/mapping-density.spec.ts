import type { Page } from '@playwright/test';
import { replayMappingSettings } from './mapping-fixture.ts';
import { expect, test } from './fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from './map.ts';
import { clippedNames, readNames } from './mapping-name-framing.ts';
import { densityCases } from './workers-table-grid.ts';
import captured from './fixtures/mapping-density-clipping.json' with { type: 'json' };
import { onCall } from './calls.ts';

/** Check the actual text and painted dots, excluding transparent hit areas. */
async function labelCollisions(page: Page) {
	return page.getByTestId('relationship-map-layer').evaluate((layer) => {
		const labels = [...layer.querySelectorAll('[data-region-label], [data-node-label]')];
		const boxes = labels.map((el) => el.getBoundingClientRect());
		const controls = [
			...document.querySelectorAll(
				'[data-testid="mapping-control-strip"], [data-testid="mapping-bottom-bar"], [data-testid="mapping-dot-key"]'
			)
		].map((el) => el.getBoundingClientRect());
		const dots = [...layer.querySelectorAll('[data-node-id]')].map((group) =>
			group
				.querySelector(
					'circle:not([data-hit-for]):not([data-focus-ring]):not([data-selected-ring])'
				)!
				.getBoundingClientRect()
		);
		return boxes.flatMap((box, i) => {
			const overlap = [...boxes.slice(i + 1), ...controls].some(
				(other) =>
					Math.min(box.right, other.right) - Math.max(box.left, other.left) > 1 &&
					Math.min(box.bottom, other.bottom) - Math.max(box.top, other.top) > 1
			);
			const coversDot = dots.some((dot) => {
				const cx = dot.x + dot.width / 2;
				const cy = dot.y + dot.height / 2;
				return (
					Math.hypot(
						Math.max(box.left - cx, cx - box.right, 0),
						Math.max(box.top - cy, cy - box.bottom, 0)
					) <
					dot.width / 2 - 1
				);
			});
			return overlap || coversDot ? [labels[i].textContent?.trim()] : [];
		});
	});
}

// Exact original dataset: 3 densities × 3 viewports × 2 schemes, one test each, so a slow
// runner spends its time per case instead of against one budget for all eighteen map loads.
// Replay settings too: no writes to the application's shared appearance settings.
const sizes = [
	{ width: 1600, height: 1000 },
	{ width: 1000, height: 1400 },
	{ width: 1024, height: 640 }
];

for (const appearance of densityCases) {
	for (const size of sizes) {
		for (const colorScheme of ['light', 'dark'] as const) {
			const tag = `${appearance.value} ${size.width}x${size.height} ${colorScheme}`;
			test(`captured Sub-grouping names fit at ${tag}`, async ({ page }) => {
				// Two map loads (open, then Reset zoom); the macOS runner needs more than the default.
				test.setTimeout(30_000);
				const settings = () => ({ ...captured.dataset.settings, density: appearance.value });
				await replayMappingSettings(page, settings);
				await onCall(page, 'loadDataset', (route) =>
					route.fulfill({
						json: { value: { ...captured.dataset, settings: settings() }, edit: null }
					})
				);
				await page.setViewportSize(size);
				await page.emulateMedia({ colorScheme, reducedMotion: 'reduce' });
				await page.goto(captured.url);
				await waitForMapInteraction(page);
				await waitForSceneReady(page);
				await expect(page.locator('html')).toHaveCSS('font-size', appearance.rootFont);
				// Names are measured text: read them only once the document's fonts are
				// ready, as the Mapping composition specs do, so a fallback font's
				// wider boxes never read as clipped.
				await page.evaluate(() => document.fonts.ready.then(() => undefined));
				const surface = page.getByTestId('relationship-map-surface');
				const camera = async () => Number(await surface.getAttribute('data-camera-revision'));
				const initial = await readNames(page);
				await expect(page.locator('[data-region-label]').first()).toBeVisible();
				expect(
					await labelCollisions(page),
					tag + ' labels overlap another label, a Worker, or the controls'
				).toEqual([]);
				expect(initial.names.length, tag).toBeGreaterThan(0);
				expect(clippedNames(initial), tag + ' initial').toEqual([]);
				const beforeZoom = await camera();
				await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
				await waitForSceneReady(page, { cameraAfter: beforeZoom });
				const beforeReset = await camera();
				await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
				await waitForSceneReady(page, { cameraAfter: beforeReset });
				await page.evaluate(() => document.fonts.ready.then(() => undefined));
				const reset = await readNames(page);
				expect(clippedNames(reset), tag + ' reset').toEqual([]);
				expect(reset.names.map((n) => n.id).sort()).toEqual(initial.names.map((n) => n.id).sort());
			});
		}
	}
}
