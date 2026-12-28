import { randomUUID } from 'node:crypto';
import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from './map.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { call } from './calls.ts';

/**
 * The map's marks hold their reading at every camera scale on the Canvas 2D surface.
 * Labels never overlap, zoom keeps label text readable, and a pointer on or near a
 * worker button still selects that Worker accurately.
 */
test.use({ reducedMotion: 'reduce' });

async function seedLegibleWorksite(request: APIRequestContext, workerCount = 6) {
	const deptId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: deptId, name: 'Department', kind: 'category', options: ['Front of House'] }
		])
	);
	expect(configured.ok()).toBeTruthy();

	const names = [
		'Ada',
		'Bo',
		'Cy',
		'Fio',
		'Gus',
		'Hana',
		...Array.from({ length: Math.max(0, workerCount - 6) }, (_, index) => `Extra ${index + 1}`)
	].slice(0, workerCount);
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

	const related = await call(
		request,
		'saveWorker',
		{
			name: names[0],
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes,
			agitations: [],
			languages: [],
			relationships: [workerIds[1], workerIds[2]],
			notes: []
		},
		{ id: workerIds[0] }
	);
	expect(related.ok(), await related.text()).toBeTruthy();

	return { deptId, workerIds };
}

async function openMap(page: Page, drawn: number) {
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect(page.locator('button[data-node-id]')).toHaveCount(drawn);
}

type DrawnDot = {
	id: string;
	name: string;
	cx: number;
	cy: number;
	width: number;
	height: number;
};

async function drawnDots(page: Page): Promise<DrawnDot[]> {
	return page.locator('button[data-node-id]').evaluateAll((buttons) =>
		buttons.map((button) => {
			const rect = button.getBoundingClientRect();
			return {
				id: button.getAttribute('data-node-id') ?? '',
				name: (button.getAttribute('aria-label') ?? '').split(',')[0],
				cx: rect.x + rect.width / 2,
				cy: rect.y + rect.height / 2,
				width: rect.width,
				height: rect.height
			};
		})
	);
}

async function readZoom(page: Page): Promise<number> {
	return Number(
		await page.getByTestId('relationship-map-surface').getAttribute('data-camera-zoom')
	);
}

async function renderedLabelHeights(page: Page): Promise<number[]> {
	return page
		.locator('span[data-node-label]')
		.evaluateAll((labels) => labels.map((label) => label.getBoundingClientRect().height));
}

async function expectLabelsDoNotOverlap(page: Page) {
	await expect.poll(() => page.locator('span[data-node-label]').count()).toBeGreaterThan(0);
	const boxes = await page.locator('span[data-node-label]').evaluateAll((labels) =>
		labels.map((label) => {
			const { x, y, width, height } = label.getBoundingClientRect();
			return {
				text: label.textContent,
				left: x,
				top: y,
				right: x + width,
				bottom: y + height
			};
		})
	);
	for (let first = 0; first < boxes.length; first += 1) {
		for (let second = first + 1; second < boxes.length; second += 1) {
			const a = boxes[first];
			const b = boxes[second];
			expect(
				a.right <= b.left + 1 ||
					b.right <= a.left + 1 ||
					a.bottom <= b.top + 1 ||
					b.bottom <= a.top + 1,
				`labels overlap: ${JSON.stringify([a, b])}`
			).toBe(true);
		}
	}
}

test('labels never overlap each other in ungrouped and grouped layouts', async ({
	page,
	request
}) => {
	const { deptId } = await seedLegibleWorksite(request);
	await openMap(page, 6);
	await expectLabelsDoNotOverlap(page);

	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect(page.locator('button[data-node-id]')).toHaveCount(6);
	await expectLabelsDoNotOverlap(page);
});

async function hitAt(page: Page, x: number, y: number): Promise<string | undefined> {
	return page.evaluate(
		([px, py]) =>
			document
				.elementFromPoint(px, py)
				?.closest('button[data-node-id]')
				?.getAttribute('data-node-id') ?? undefined,
		[x, y]
	);
}

function cardName(page: Page) {
	return page.getByRole('region', { name: 'Worker details' }).getByRole('heading');
}

async function selectWorker(page: Page, name: string) {
	const worker = page.getByRole('button', { name: new RegExp(`^${name}, `) });
	await expect(worker).toBeAttached();
	await worker.click();
}

test('accessible overlay exposes every worker, tie count, and selection state', async ({
	page,
	request
}) => {
	await seedLegibleWorksite(request);
	await openMap(page, 6);
	const surface = page.getByTestId('relationship-map-surface');
	await expect(surface.locator('canvas')).toBeVisible();
	await expect(surface).toHaveAttribute('data-tie-count', '2');
	await expect(surface.locator('button[data-node-id]')).toHaveCount(6);

	for (const [name, count] of [
		['Ada', 2],
		['Bo', 1],
		['Cy', 1],
		['Fio', 0],
		['Gus', 0],
		['Hana', 0]
	] as const) {
		await expect(
			surface.getByRole('button', {
				name: `${name}, Unassessed, ${count} relationship${count === 1 ? '' : 's'}`,
				exact: true
			})
		).toHaveCount(1);
	}

	await selectWorker(page, 'Ada');
	await expect(cardName(page)).toHaveText('Ada');
	await expect(surface.getByRole('button', { name: /^Ada, / })).toHaveAttribute(
		'aria-pressed',
		'true'
	);

	await page.getByRole('button', { name: 'Isolate' }).click();
	await expect(page.getByText('direct ·')).toHaveCount(0);
});

test('card lists neighbours alphabetically with relationship counts', async ({ page, request }) => {
	await seedLegibleWorksite(request);
	await openMap(page, 6);
	await selectWorker(page, 'Ada');
	const rows = page.getByRole('region', { name: 'Worker details' }).locator('ul li button');
	await expect(rows).toHaveCount(2);
	await expect(rows.nth(0)).toContainText('Bo');
	await expect(rows.nth(0)).toContainText('1');
	await expect(rows.nth(1)).toContainText('Cy');
	await expect(rows.nth(1)).toContainText('1');
});

test('size and Isolate readings fit in two reserved key rows', async ({ page, request }) => {
	await seedLegibleWorksite(request);
	await openMap(page, 6);
	await selectWorker(page, 'Ada');
	await page.getByRole('button', { name: 'Isolate' }).click();
	const list = page.getByRole('group', { name: 'Assessment color key' }).getByRole('list');

	for (const width of [1024, 1440]) {
		await page.setViewportSize({ width, height: 900 });
		const tops = await list
			.locator(':scope > li')
			.evaluateAll((items) => items.map((item) => Math.round(item.getBoundingClientRect().top)));
		const layout = await list.locator(':scope > li').evaluateAll((items) =>
			items.map((item) => ({
				text: item.textContent?.trim(),
				x: Math.round(item.getBoundingClientRect().x),
				width: Math.round(item.getBoundingClientRect().width),
				y: Math.round(item.getBoundingClientRect().y)
			}))
		);
		const rows: number[] = [];
		for (const top of tops.sort((a, b) => a - b)) {
			if (rows.every((rowTop) => Math.abs(top - rowTop) > 10)) rows.push(top);
		}
		expect(rows.length, `key rows at ${width}px: ${JSON.stringify(layout)}`).toBeLessThanOrEqual(2);
	}
});

test('zoom preserves readable name size', async ({ page, request }) => {
	await seedLegibleWorksite(request);
	await openMap(page, 6);
	const surface = page.getByTestId('relationship-map-surface');
	const fitHeights = await renderedLabelHeights(page);
	const zoom = await readZoom(page);
	expect(fitHeights.length).toBeGreaterThan(0);
	expect(Math.min(...fitHeights)).toBeGreaterThanOrEqual(10);
	await expect(surface).toHaveAttribute('data-tie-count', '2');

	await page.getByRole('application', { name: /Relationship map/ }).focus();
	await page.keyboard.press('+');
	await page.keyboard.press('+');
	await expect.poll(() => readZoom(page)).toBeGreaterThan(zoom);
	await waitForSceneReady(page);
	const closerHeights = await renderedLabelHeights(page);
	expect(closerHeights.length).toBeGreaterThan(0);
	for (const height of closerHeights) {
		expect(Math.abs(height - fitHeights[0])).toBeLessThanOrEqual(3);
	}
});

test('a near miss inside the hit target selects the worker', async ({ page, request }) => {
	await seedLegibleWorksite(request);
	await openMap(page, 6);

	const viewport = page.viewportSize()!;
	await expect
		.poll(async () =>
			(await drawnDots(page)).every(
				(dot) => dot.cx > 0 && dot.cx < viewport.width && dot.cy > 0 && dot.cy < viewport.height
			)
		)
		.toBe(true);
	const dots = await drawnDots(page);
	const miss: { dot: DrawnDot; x: number }[] = [];
	for (const dot of dots) {
		const x = dot.cx + 7;
		if ((await hitAt(page, x, dot.cy)) === dot.id) miss.push({ dot, x });
	}
	expect(miss.length, 'a Worker with room for a near miss').toBeGreaterThan(0);

	const { dot, x } = miss[0];
	await page.mouse.click(x, dot.cy);
	await expect(cardName(page)).toHaveText(dot.name);
});

test('distinct dots each select themselves', async ({ page, request }) => {
	const workerCount = 40;
	const { deptId } = await seedLegibleWorksite(request, workerCount);

	await page.goto(`/mapping?group=${deptId}`);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect(page.locator('button[data-node-id]')).toHaveCount(workerCount);

	const surfaceBox = (await page.getByTestId('relationship-map-surface').boundingBox())!;
	const dockLeft = surfaceBox.x + surfaceBox.width - 12 - 320;
	const dots = await drawnDots(page);
	const reachable: DrawnDot[] = [];
	for (const dot of dots) {
		if (
			dot.cx >= dockLeft ||
			dot.cy < surfaceBox.y + 70 ||
			dot.cy > surfaceBox.y + surfaceBox.height - 60
		) {
			continue;
		}
		if ((await hitAt(page, dot.cx, dot.cy)) === dot.id) {
			reachable.push(dot);
			if (reachable.length >= 2) break;
		}
	}
	expect(reachable.length, 'two clickable dots clear of the card dock').toBe(2);

	const [first, second] = reachable;
	await page.mouse.click(first.cx, first.cy);
	await expect(cardName(page)).toHaveText(first.name);

	await page.mouse.click(second.cx, second.cy);
	await expect(cardName(page)).toHaveText(second.name);
});
