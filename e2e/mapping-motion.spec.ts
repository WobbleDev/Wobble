/**
 * Motion and reduced-motion settlement contracts on the Canvas 2D lab surface:
 * reduced motion settles immediately on scene load and Isolate toggles, while normal
 * motion glides the camera and reports idle once complete.
 */
import type { Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from './map.ts';
import free from './fixtures/mapping-reset-zoom-free.json' with { type: 'json' };
import { onCall } from './calls.ts';

const { dataset } = free;

const surface = (page: Page) => page.getByTestId('relationship-map-surface');
const isolate = (page: Page) =>
	page.getByTestId('relationship-map-canvas').getByRole('button', { name: 'Isolate', exact: true });
/** Has Relationships, so Isolate draws a neighbourhood with ghosted second-degree workers. */
const selected = dataset.workers[8]!.id;

async function readCamera(page: Page) {
	const root = surface(page);
	return {
		x: Number(await root.getAttribute('data-camera-x')),
		y: Number(await root.getAttribute('data-camera-y')),
		zoom: Number(await root.getAttribute('data-camera-zoom')),
		revision: Number(await root.getAttribute('data-camera-revision'))
	};
}

async function open(page: Page, motion: 'reduce' | 'no-preference') {
	let served = structuredClone(dataset);
	await page.emulateMedia({ reducedMotion: motion });
	await page.setViewportSize({ width: 1280, height: 860 });
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: served, edit: null } })
	);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	return {
		async untie(count: number) {
			served = structuredClone(dataset);
			const cut = new Set(served.workers.slice(0, count).map(({ id }) => id));
			for (const worker of served.workers)
				worker.relationships = cut.has(worker.id)
					? []
					: worker.relationships.filter((id) => !cut.has(id));
			const before = await surface(page).getAttribute('data-scene-revision');
			await page.evaluate(
				(worksiteId) =>
					window.dispatchEvent(
						new CustomEvent('wobble://sync-updated', { detail: { worksiteId } })
					),
				served.worksite.id
			);
			await expect(surface(page)).not.toHaveAttribute('data-scene-revision', before ?? '');
		}
	};
}

async function select(page: Page) {
	await page.locator(`button[data-node-id="${selected}"]`).dispatchEvent('click', { detail: 1 });
	await expect(isolate(page)).toBeVisible();
	await waitForSceneReady(page);
}

test('first render settles ready and idle immediately when motion is reduced', async ({ page }) => {
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: dataset, edit: null } })
	);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await expect(surface(page)).toHaveAttribute('data-scene-ready', 'true');
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
	await expect(surface(page)).not.toHaveAttribute('data-scene-error', /.+/);
});

test('Isolate updates node count and camera smoothly with motion allowed', async ({ page }) => {
	await open(page, 'no-preference');
	const total = await surface(page).getAttribute('data-node-count');
	await select(page);
	const before = await readCamera(page);

	const cameraSamples = surface(page).evaluate(
		(el) =>
			new Promise<number[]>((resolve) => {
				const zooms: number[] = [];
				const tick = () => {
					zooms.push(Number(el.getAttribute('data-camera-zoom')));
					if (el.hasAttribute('data-camera-idle') && zooms.length > 1) resolve(zooms);
					else requestAnimationFrame(tick);
				};
				requestAnimationFrame(tick);
			})
	);

	await isolate(page).click();
	const zooms = await cameraSamples;
	await waitForSceneReady(page, { cameraAfter: before.revision });
	const isolatedCount = Number(await surface(page).getAttribute('data-node-count'));
	expect(isolatedCount).toBeLessThan(Number(total));
	expect(zooms.length).toBeGreaterThan(1);

	const afterIsolate = await readCamera(page);
	await isolate(page).click();
	await waitForSceneReady(page, { cameraAfter: afterIsolate.revision });
	await expect(surface(page)).toHaveAttribute('data-node-count', total ?? '');
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
});

test('nothing glides on Isolate or sync when motion is reduced', async ({ page }) => {
	const map = await open(page, 'reduce');
	const total = await surface(page).getAttribute('data-node-count');
	await select(page);

	const before = await readCamera(page);
	await isolate(page).click();
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
	await expect(surface(page)).toHaveAttribute('data-scene-ready', 'true');
	const isolated = await readCamera(page);
	expect(isolated.revision).toBeGreaterThan(before.revision);
	expect(Number(await surface(page).getAttribute('data-node-count'))).toBeLessThan(Number(total));

	await isolate(page).click();
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
	await expect(surface(page)).toHaveAttribute('data-node-count', total ?? '');

	const positions = () =>
		page
			.locator('button[data-node-id]')
			.evaluateAll((buttons) =>
				buttons.map((b) => [b.getAttribute('data-world-x'), b.getAttribute('data-world-y')])
			);
	const beforeSync = await positions();
	await map.untie(20);
	await waitForSceneReady(page);
	const afterSync = await positions();
	expect(afterSync).not.toEqual(beforeSync);
	await expect(surface(page)).toHaveAttribute('data-camera-idle', 'true');
});
