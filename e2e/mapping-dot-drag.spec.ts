import { randomUUID } from 'node:crypto';
import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { call } from './calls.ts';

test.use({ reducedMotion: 'reduce' });

const base = {
	email: '',
	phone: '',
	assessment: 'Unassessed',
	agitations: [],
	languages: [],
	notes: []
};

async function seedDepartment(request: APIRequestContext) {
	const deptId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House', 'Kitchen'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const names = ['Ada', 'Bo', 'Cy', 'Fio', 'Gus', 'Hana'];
	const ids: string[] = [];
	for (const [index, name] of names.entries()) {
		const department = index < 4 ? 'Front of House' : 'Kitchen';
		const created = await call(request, 'createWorker', {
			...base,
			attributes: wireWorkerAttributes({ [deptId]: department }),
			name,
			relationships: []
		});
		expect(created.status(), await created.text()).toBe(201);
		ids.push((await created.json()).worker.id);
	}
	const related = await call(
		request,
		'saveWorker',
		{
			...base,
			attributes: wireWorkerAttributes({ [deptId]: 'Front of House' }),
			name: 'Ada',
			relationships: [ids[1], ids[2]]
		},
		{ id: ids[0] }
	);
	expect(related.ok(), await related.text()).toBeTruthy();
	return { deptId, ids };
}

async function readCamera(page: Page) {
	const surface = page.getByTestId('relationship-map-surface');
	return {
		x: Number(await surface.getAttribute('data-camera-x')),
		y: Number(await surface.getAttribute('data-camera-y')),
		zoom: Number(await surface.getAttribute('data-camera-zoom'))
	};
}

async function readWorldPositions(page: Page) {
	return page.locator('button[data-node-id]').evaluateAll((buttons) =>
		buttons
			.map((button) => ({
				id: button.getAttribute('data-node-id') ?? '',
				x: Number(button.getAttribute('data-world-x')),
				y: Number(button.getAttribute('data-world-y'))
			}))
			.sort((a, b) => a.id.localeCompare(b.id))
	);
}

async function centreOf(page: Page, selector: string) {
	const box = (await page.locator(selector).first().boundingBox())!;
	return { x: box.x + box.width / 2, y: box.y + box.height / 2 };
}

test('clicking a worker dot opens Worker details for that worker', async ({ page, request }) => {
	const { ids } = await seedDepartment(request);

	await page.setViewportSize({ width: 1400, height: 800 });
	await page.goto('/mapping');
	await expect(page.locator('button[data-node-id]')).toHaveCount(6);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	const dot = page.locator(`button[data-node-id="${ids[0]}"]`);
	await dot.click();
	await expect(dot).toHaveAttribute('aria-pressed', 'true');
	const card = page.getByRole('region', { name: 'Worker details' });
	await expect(card).toBeVisible();
	await expect(card.getByRole('heading')).toHaveText('Ada');
});

test('dragging from a worker dot pans the camera without moving geometry or selecting', async ({
	page,
	request
}) => {
	const { ids } = await seedDepartment(request);

	await page.setViewportSize({ width: 1400, height: 800 });
	await page.goto('/mapping');
	await expect(page.locator('button[data-node-id]')).toHaveCount(6);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	const cameraBefore = await settled(() => readCamera(page));
	const worldBefore = await readWorldPositions(page);
	const start = await centreOf(page, `button[data-node-id="${ids[0]}"]`);

	await page.mouse.move(start.x, start.y);
	await page.mouse.down();
	await page.mouse.move(start.x + 60, start.y + 40, { steps: 8 });
	await page.mouse.up();
	await waitForSceneReady(page);

	const cameraAfter = await settled(() => readCamera(page));
	const worldAfter = await readWorldPositions(page);

	// Dragging right/down pans the camera center left/up in world units.
	expect(-(cameraAfter.x - cameraBefore.x) * cameraBefore.zoom).toBeCloseTo(60, 0);
	expect(-(cameraAfter.y - cameraBefore.y) * cameraBefore.zoom).toBeCloseTo(40, 0);
	expect(cameraAfter.zoom).toBe(cameraBefore.zoom);
	expect(worldAfter).toEqual(worldBefore);
	await expect(page.locator(`button[data-node-id="${ids[0]}"]`)).toHaveAttribute(
		'aria-pressed',
		'false'
	);
	await expect(page.getByRole('region', { name: 'Worker details' })).toHaveCount(0);
});

test('dragging from a grouped region pans the camera without moving geometry or selecting', async ({
	page,
	request
}) => {
	const { deptId } = await seedDepartment(request);

	await page.setViewportSize({ width: 1400, height: 800 });
	await page.goto(`/mapping?group=${deptId}`);
	await expect(page.locator('button[data-node-id]')).toHaveCount(6);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);

	const heading = page.locator('span[data-region-label]').first();
	await expect(heading).toBeVisible();
	const cameraBefore = await settled(() => readCamera(page));
	const worldBefore = await readWorldPositions(page);
	const start = await centreOf(page, 'span[data-region-label]');

	await page.mouse.move(start.x, start.y);
	await page.mouse.down();
	await page.mouse.move(start.x + 70, start.y + 45, { steps: 8 });
	await page.mouse.up();
	await waitForSceneReady(page);

	const cameraAfter = await settled(() => readCamera(page));
	const worldAfter = await readWorldPositions(page);

	expect(-(cameraAfter.x - cameraBefore.x) * cameraBefore.zoom).toBeCloseTo(70, 0);
	expect(-(cameraAfter.y - cameraBefore.y) * cameraBefore.zoom).toBeCloseTo(45, 0);
	expect(cameraAfter.zoom).toBe(cameraBefore.zoom);
	expect(worldAfter).toEqual(worldBefore);
	await expect(page.locator('button[data-node-id][aria-pressed="true"]')).toHaveCount(0);
	await expect(page.getByRole('region', { name: 'Worker details' })).toHaveCount(0);
});
