import { type APIRequestContext, type Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { call } from './calls.ts';

// Touch capability is present before layout; toggling it mid-gesture changes input metrics.
test.use({ reducedMotion: 'reduce', hasTouch: true });

/** Three Workers, one of them related to the other two, and one Category. */
async function seedMappedWorkers(request: APIRequestContext) {
	const deptId = crypto.randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const ids: string[] = [];
	for (const name of ['Ada', 'Grace', 'Lin']) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({ [deptId]: 'Front of House' }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status(), await created.text()).toBe(201);
		ids.push((await created.json()).worker.id);
	}

	const related = await call(
		request,
		'saveWorker',
		{
			name: 'Ada',
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: wireWorkerAttributes({ [deptId]: 'Front of House' }),
			agitations: [],
			languages: [],
			relationships: [ids[1], ids[2]],
			notes: []
		},
		{ id: ids[0] }
	);
	expect(related.ok()).toBeTruthy();
}

/** The camera's world center and zoom, published on the Canvas 2D surface. */
async function readCamera(page: Page) {
	const surface = page.getByTestId('relationship-map-surface');
	const rawX = await surface.getAttribute('data-camera-x');
	const rawY = await surface.getAttribute('data-camera-y');
	const rawZoom = await surface.getAttribute('data-camera-zoom');
	expect(rawX, 'camera x attribute').not.toBeNull();
	expect(rawY, 'camera y attribute').not.toBeNull();
	expect(rawZoom, 'camera zoom attribute').not.toBeNull();
	return { x: Number(rawX), y: Number(rawY), zoom: Number(rawZoom) };
}

/**
 * Drags with a synthesized finger.
 *
 * `touch-action: none` and the 4px capture threshold mean a touch pan is entirely
 * the component's own gesture handling, and `lostpointercapture` bubbles — so a
 * regression there is invisible to a mouse drag and to any layout assertion.
 */
async function touchDrag(page: Page, from: { x: number; y: number }, to: { x: number; y: number }) {
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });

	const steps = 6;
	await cdp.send('Input.dispatchTouchEvent', {
		type: 'touchStart',
		touchPoints: [{ x: from.x, y: from.y }]
	});
	for (let step = 1; step <= steps; step++) {
		await cdp.send('Input.dispatchTouchEvent', {
			type: 'touchMove',
			touchPoints: [
				{
					x: from.x + ((to.x - from.x) * step) / steps,
					y: from.y + ((to.y - from.y) * step) / steps
				}
			]
		});
	}
	await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
	await cdp.detach();
}

/**
 * Taps with a synthesized finger: down and up, no move in between. Any
 * `touchMove` — even at the same point — can read as a drag and cost the tap its
 * synthesized click, which is not what a finger on a node does.
 */
async function touchTap(page: Page, at: { x: number; y: number }) {
	const cdp = await page.context().newCDPSession(page);
	await cdp.send('Emulation.setTouchEmulationEnabled', { enabled: true, maxTouchPoints: 1 });
	await cdp.send('Input.dispatchTouchEvent', {
		type: 'touchStart',
		touchPoints: [{ x: at.x, y: at.y }]
	});
	await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
	await cdp.detach();
}

test('a touch drag pans the relationship map the full distance', async ({ page, request }) => {
	await seedMappedWorkers(request);
	await page.setViewportSize({ width: 390, height: 844 });
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	const surface = page.getByTestId('relationship-map-surface');
	await expect(surface.locator('canvas')).toBeVisible();
	const bounds = await surface.boundingBox();
	expect(bounds).not.toBeNull();

	const before = await settled(() => readCamera(page));
	const from = { x: bounds!.x + bounds!.width / 2, y: bounds!.y + bounds!.height / 2 };
	await touchDrag(page, from, { x: from.x + 100, y: from.y + 60 });
	const after = await settled(() => readCamera(page));

	// A drag that stops after the first step lands around (10, 6): the whole
	// gesture has to count, not just the step that took capture.
	// Dragging right/down moves the camera center left/up in world units.
	expect(-(after.x - before.x) * before.zoom).toBeGreaterThan(90);
	expect(-(after.y - before.y) * before.zoom).toBeGreaterThan(50);
	expect(after.zoom).toBe(before.zoom);
	expect(await page.evaluate(() => window.scrollY)).toBe(0);
});

test('a touch tap still selects the Worker under the finger @flaky', async ({ page, request }) => {
	await seedMappedWorkers(request);
	await page.setViewportSize({ width: 390, height: 844 });
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	const node = page.getByRole('button', { name: /^Ada, / });
	await expect(node).toBeVisible();
	const box = await node.boundingBox();
	expect(box).not.toBeNull();
	// The surface must be sized to the drawable area, not the wrapper containing
	// the mobile toolbars. A visible node can otherwise sit under the legend.
	const application = page.getByRole('application', { name: /Relationship map/ });
	const surfaceBox = await application.boundingBox();
	await page.evaluate(() => {
		const surface = document.querySelector<HTMLElement>('[role="application"]');
		if (!surface) throw new Error('relationship map surface is missing');
		surface.addEventListener(
			'pointerup',
			() => {
				document.documentElement.dataset.touchPointerUp = JSON.stringify({
					camera: {
						x: Number(surface.getAttribute('data-camera-x')),
						y: Number(surface.getAttribute('data-camera-y')),
						zoom: Number(surface.getAttribute('data-camera-zoom'))
					},
					panning: surface.classList.contains('cursor-grabbing')
				});
			},
			{ capture: true, once: true }
		);
	});

	expect(surfaceBox).not.toBeNull();
	expect(box!.y + box!.height / 2).toBeGreaterThanOrEqual(surfaceBox!.y);
	expect(box!.y + box!.height / 2).toBeLessThanOrEqual(surfaceBox!.y + surfaceBox!.height);
	const cameraBeforeTap = await readCamera(page);
	await touchTap(page, { x: box!.x + box!.width / 2, y: box!.y + box!.height / 2 });
	await expect
		.poll(() => page.locator('html').getAttribute('data-touch-pointer-up'))
		.not.toBeNull();
	const pointerUp = JSON.parse((await page.locator('html').getAttribute('data-touch-pointer-up'))!);
	await page
		.locator('html')
		.evaluate((element) => element.removeAttribute('data-touch-pointer-up'));
	// Read before the synthetic click opens the in-flow dossier and refits the camera.
	expect(pointerUp.camera).toEqual(cameraBeforeTap);
	expect(pointerUp.panning).toBe(false);

	await expect(node).toHaveAttribute('aria-pressed', 'true');
	await expect(page).not.toHaveURL(/sel=/);
	// A finger has no hover, so the tap is the only way to reach the Worker's details.
	const card = page.getByRole('region', { name: 'Worker details' });
	await expect(card).toBeVisible();
	await expect(card).toContainText('Ada');
	await expect(card).toContainText('Assessment');
	await expect(card).toContainText('Relationships');
});
