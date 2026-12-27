import type { Page } from '@playwright/test';
import { replayMappingSettings } from './mapping-fixture.ts';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { densityCases } from './workers-table-grid.ts';
import captured from './fixtures/mapping-density-clipping.json' with { type: 'json' };
import { onCall } from './calls.ts';

type Rect = { left: number; top: number; right: number; bottom: number };

type LabelReading = {
	usable: Rect;
	chrome: { id: string; box: Rect }[];
	names: { id: string; text: string; box: Rect }[];
	regions: { key: string; text: string; box: Rect }[];
	buttons: number;
};

async function readSurfaceLabels(page: Page): Promise<LabelReading> {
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
		const canvas = rectOf(surface);
		const strip = document.querySelector('[data-testid="mapping-control-strip"]');
		const stripBox = strip ? rectOf(strip) : undefined;
		return {
			usable: { ...canvas, top: Math.max(canvas.top, stripBox?.bottom ?? canvas.top) },
			chrome: ['mapping-bottom-bar', 'mapping-dot-key'].flatMap((testId) => {
				const el = document.querySelector(`[data-testid="${testId}"]`);
				if (!el) return [];
				const box = rectOf(el);
				return box.top < canvas.bottom && box.bottom > canvas.top ? [{ id: testId, box }] : [];
			}),
			names: [...surface.querySelectorAll<HTMLSpanElement>('span[data-node-label]')].map((el) => ({
				id: el.dataset.nodeLabel!,
				text: el.textContent?.trim() ?? '',
				box: rectOf(el)
			})),
			regions: [...surface.querySelectorAll<HTMLSpanElement>('span[data-region-label]')].map(
				(el) => ({
					key: el.dataset.regionLabel!,
					text: el.textContent?.trim() ?? '',
					box: rectOf(el)
				})
			),
			buttons: surface.querySelectorAll('button[data-node-id]').length
		};
	});
}

function overlaps(a: Rect, b: Rect, tolerance = 1): boolean {
	return (
		Math.min(a.right, b.right) - Math.max(a.left, b.left) > tolerance &&
		Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > tolerance
	);
}

function clippedLabels(reading: LabelReading, tolerance = 1): string[] {
	const { usable } = reading;
	return [...reading.names, ...reading.regions].flatMap(({ text, box }) => {
		const outside =
			box.left < usable.left - tolerance ||
			box.right > usable.right + tolerance ||
			box.top < usable.top - tolerance ||
			box.bottom > usable.bottom + tolerance;
		const covered = reading.chrome.some(({ box: c }) => overlaps(box, c, tolerance));
		return outside || covered ? [text] : [];
	});
}

function labelCollisions(reading: LabelReading): string[] {
	const all = [...reading.regions, ...reading.names];
	const hits: string[] = [];
	for (let i = 0; i < all.length; i += 1) {
		for (let j = i + 1; j < all.length; j += 1) {
			if (overlaps(all[i].box, all[j].box)) {
				hits.push(`${all[i].text} / ${all[j].text}`);
			}
		}
	}
	return hits;
}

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
				await page.evaluate(() => document.fonts.ready.then(() => undefined));

				const surface = page.getByTestId('relationship-map-surface');
				const camera = async () => Number(await surface.getAttribute('data-camera-revision'));
				await expect(page.locator('span[data-region-label]').first()).toBeVisible();

				const initial = await settled(() => readSurfaceLabels(page));
				expect(initial.buttons, tag).toBeGreaterThan(0);
				expect(initial.names.length, tag).toBeGreaterThan(0);
				expect(labelCollisions(initial), `${tag} label overlaps`).toEqual([]);
				expect(clippedLabels(initial), `${tag} initial`).toEqual([]);

				const beforeZoom = await camera();
				await page.getByRole('button', { name: 'Zoom in', exact: true }).click();
				await waitForSceneReady(page, { cameraAfter: beforeZoom });

				const beforeReset = await camera();
				await page.getByRole('button', { name: 'Reset zoom', exact: true }).click();
				await waitForSceneReady(page, { cameraAfter: beforeReset });
				await page.evaluate(() => document.fonts.ready.then(() => undefined));

				const reset = await settled(() => readSurfaceLabels(page));
				expect(clippedLabels(reset), `${tag} reset`).toEqual([]);
				expect(reset.names.map((n) => n.id).sort()).toEqual(initial.names.map((n) => n.id).sort());
			});
		}
	}
}
