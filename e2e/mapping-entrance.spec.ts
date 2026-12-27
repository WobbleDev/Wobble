import { expect, test } from './fixtures.ts';
import type { Page } from '@playwright/test';
import { openWorkersTable } from './workers-table-page.ts';
import { waitForMapReady, waitForSceneReady } from './map.ts';

/** Records, every frame, where the first worker button sits inside the surface once ready. */
async function watchCanvas(page: Page) {
	await page.evaluate(() => {
		const frames: { ready: boolean; idle: boolean; x: number; y: number }[] = [];
		(window as unknown as { __frames: typeof frames }).__frames = frames;
		const tick = () => {
			const surface = document.querySelector('[data-testid="relationship-map-surface"]');
			const dot = document.querySelector('button[data-node-id]');
			if (surface && dot && surface.hasAttribute('data-scene-ready')) {
				const surfaceBox = surface.getBoundingClientRect();
				const box = dot.getBoundingClientRect();
				frames.push({
					ready: surface.hasAttribute('data-scene-ready'),
					idle: surface.hasAttribute('data-camera-idle'),
					x: box.x - surfaceBox.x,
					y: box.y - surfaceBox.y
				});
			}
			requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
	});
}

async function frames(page: Page) {
	return page.evaluate(
		() =>
			(window as unknown as { __frames: { ready: boolean; idle: boolean; x: number; y: number }[] })
				.__frames
	);
}

test('the map arrives ready in place and does not slide after settling', async ({
	page,
	request
}) => {
	await openWorkersTable(page, request);
	await watchCanvas(page);
	await page.getByRole('link', { name: 'Mapping', exact: true }).first().click();
	await waitForMapReady(page);
	await waitForSceneReady(page);
	await page.waitForTimeout(300);

	const seen = await frames(page);
	expect(seen.length).toBeGreaterThan(0);
	const xs = seen.map((frame) => frame.x);
	const ys = seen.map((frame) => frame.y);
	expect(Math.max(...xs) - Math.min(...xs)).toBeLessThanOrEqual(1);
	expect(Math.max(...ys) - Math.min(...ys)).toBeLessThanOrEqual(1);
	expect(seen.at(-1)!.ready).toBe(true);
	expect(seen.at(-1)!.idle).toBe(true);
});

test('the map shows ready and idle at once when motion is reduced', async ({ page, request }) => {
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await openWorkersTable(page, request);
	await watchCanvas(page);
	await page.getByRole('link', { name: 'Mapping', exact: true }).first().click();
	await waitForMapReady(page);
	await waitForSceneReady(page);

	const seen = await frames(page);
	expect(seen.length).toBeGreaterThan(0);
	expect(seen[0]!.ready).toBe(true);
	expect(seen[0]!.idle).toBe(true);
});
