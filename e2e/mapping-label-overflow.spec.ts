import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { createWorker } from './api.ts';
import { wireDefinitions } from './answer-wire.ts';
import density from './fixtures/mapping-density-clipping.json' with { type: 'json' };
import underKey from './fixtures/mapping-name-under-key.json' with { type: 'json' };
import { call, onCall } from './calls.ts';

/**
 * The desktop floor: at 1024×640 a dense drawing can run out of clear spots for a
 * resting name, so the Canvas 2D renderer drops colliding resting names rather than
 * overprinting them. This pins no-overprint and hover/keyboard reveal at the floor,
 * plus the Worker details panel's `+N more` scroll cue.
 */
test.use({ reducedMotion: 'reduce' });

const FLOOR = { width: 1024, height: 640 };

type Rect = { left: number; top: number; right: number; bottom: number };

type NameReading = {
	usable: Rect;
	chrome: { id: string; box: Rect }[];
	names: { id: string; text: string; box: Rect }[];
};

async function readNames(page: Page): Promise<NameReading> {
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
			}))
		};
	});
}

function clippedNames(reading: NameReading, tolerancePx = 1): string[] {
	const { usable } = reading;
	return reading.names.flatMap(({ text, box }) => {
		const outside =
			box.left < usable.left - tolerancePx ||
			box.right > usable.right + tolerancePx ||
			box.top < usable.top - tolerancePx ||
			box.bottom > usable.bottom + tolerancePx;
		const covered = reading.chrome.some(
			({ box: c }) =>
				box.left < c.right - tolerancePx &&
				box.right > c.left + tolerancePx &&
				box.top < c.bottom - tolerancePx &&
				box.bottom > c.top + tolerancePx
		);
		return outside || covered ? [text] : [];
	});
}

/** A small Worksite with one Worker holding seven stored Relationships. */
async function seedSevenRelationships(request: APIRequestContext): Promise<string> {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	const friends: string[] = [];
	for (let index = 1; index <= 7; index += 1) {
		friends.push(await createWorker(request, { name: `Related ${index}` }));
	}
	return createWorker(request, { name: 'Seven Ties', relationships: friends });
}

async function openDenseFloor(page: Page) {
	await page.setViewportSize(FLOOR);
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: density.dataset, edit: null } })
	);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await expect(page.locator('button[data-node-id]')).toHaveCount(60);
}

test(`dense ${FLOOR.width}×${FLOOR.height} names never overprint; an unnamed Worker appears on hover`, async ({
	page
}) => {
	await openDenseFloor(page);
	const reading = await settled(() => readNames(page));
	expect(reading.names.length, 'the dense map draws names').toBeGreaterThan(0);
	for (let i = 0; i < reading.names.length; i += 1) {
		for (let j = i + 1; j < reading.names.length; j += 1) {
			const a = reading.names[i].box;
			const b = reading.names[j].box;
			expect(
				a.left < b.right - 1 &&
					b.left < a.right - 1 &&
					a.top < b.bottom - 1 &&
					b.top < a.bottom - 1,
				`${reading.names[i].text} and ${reading.names[j].text} overprint`
			).toBe(false);
		}
	}

	const dots = await page
		.locator('button[data-node-id]')
		.evaluateAll((buttons) => buttons.map((button) => button.getAttribute('data-node-id')!));
	const named = new Set(reading.names.map((name) => name.id));
	const dropped = dots.find((id) => !named.has(id));
	expect(dropped, 'the dense floor does not name every Worker at rest').toBeDefined();
	await page.locator(`button[data-node-id="${dropped}"]`).hover();
	await expect(page.locator(`span[data-node-label="${dropped}"]`)).toHaveCount(1);
});

test(`dense grouped ${FLOOR.width}×${FLOOR.height}: resting names clear the keys, and hover or selection reveals an unnamed Worker`, async ({
	page
}) => {
	await page.setViewportSize(FLOOR);
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: underKey.dataset, edit: null } })
	);
	await page.goto(`/mapping?group=${underKey.dataset.attributes[0].id}`);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	const reading = await settled(() => readNames(page));
	expect(reading.names.length, 'the map draws names').toBeGreaterThan(0);
	expect(clippedNames(reading), 'names clipped or under a key').toEqual([]);

	const dots = await page
		.locator('button[data-node-id]')
		.evaluateAll((buttons) => buttons.map((button) => button.getAttribute('data-node-id')!));
	const named = new Set(reading.names.map((n) => n.id));
	const id = !named.has(underKey.leftOffWorkerId)
		? underKey.leftOffWorkerId
		: dots.find((candidate) => !named.has(candidate));
	if (!id) return;

	const name = page.locator(`span[data-node-label="${id}"]`);
	await expect(name).toHaveCount(0);
	const point = await page.locator(`button[data-node-id="${id}"]`).evaluate((button) => {
		const box = button.getBoundingClientRect();
		for (let y = Math.ceil(box.top); y < box.bottom; y += 1)
			for (let x = Math.ceil(box.left); x < box.right; x += 1)
				if (document.elementFromPoint(x, y) === button) return { x, y };
		return undefined;
	});
	if (point) {
		await page.mouse.move(point.x, point.y);
		await expect(name).toHaveCount(1);
		await page.mouse.move(0, 0);
		await expect(name).toHaveCount(0);
	}
	await page.locator(`button[data-node-id="${id}"]`).focus();
	await page.keyboard.press('Enter');
	await expect(name).toHaveCount(1);
});

test('a Worker details panel says how many Relationships sit below the list fold', async ({
	page,
	request
}) => {
	await seedSevenRelationships(request);
	await page.setViewportSize(FLOOR);
	await page.goto('/mapping');
	await waitForMapInteraction(page);

	const worker = page.getByRole('button', { name: /^Seven Ties, Unassessed, 7 relationships/ });
	await expect(worker).toBeAttached();
	await worker.click();
	const card = page.getByRole('region', { name: 'Worker details' });
	await expect(card.getByRole('heading', { name: 'Seven Ties' })).toBeVisible();
	await expect(card.locator('ul li button')).toHaveCount(7);

	const list = card.locator('[data-relationships-list]');
	const more = card.locator('[data-relationships-more]');
	await expect
		.poll(() => list.evaluate((element) => element.scrollHeight > element.clientHeight))
		.toBe(true);
	await expect(more).toHaveText(/^\+\d+ more$/);
	await expect
		.poll(() => list.evaluate((element) => getComputedStyle(element).maskImage))
		.toContain('linear-gradient');

	const cue = await card.evaluate((section) => {
		const more = section.querySelector<HTMLElement>('[data-relationships-more]')!;
		const list = section.querySelector<HTMLElement>('[data-relationships-list]')!;
		const cueBox = more.getBoundingClientRect();
		const cardBox = section.getBoundingClientRect();
		const listBox = list.getBoundingClientRect();
		const rows = [...list.querySelectorAll('li')];
		const fullyVisible = rows.filter(
			(row) => row.getBoundingClientRect().bottom <= listBox.bottom + 0.5
		).length;
		return {
			cueTop: cueBox.top,
			cueBottom: cueBox.bottom,
			cardTop: cardBox.top,
			cardBottom: cardBox.bottom,
			cardScrollTop: section.scrollTop,
			cardScrolls: section.scrollHeight > section.clientHeight,
			fullyVisible,
			rows: rows.length,
			text: more.textContent?.trim() ?? ''
		};
	});
	expect(cue.cardScrollTop, 'the card opens unscrolled').toBe(0);
	expect(cue.cardScrolls, 'the whole card fits without its own scrollbar').toBe(false);
	expect(cue.cueTop, 'the cue is below the card top').toBeGreaterThanOrEqual(cue.cardTop);
	expect(cue.cueBottom, 'the cue is inside the card and the viewport').toBeLessThanOrEqual(
		Math.min(cue.cardBottom, FLOOR.height)
	);
	expect(cue.text, 'the cue counts the rows that are not fully visible').toBe(
		`+${cue.rows - cue.fullyVisible} more`
	);

	await list.evaluate((element) => {
		element.scrollTop = element.scrollHeight;
	});
	await expect(more).toHaveCount(0);
	await expect
		.poll(() => list.evaluate((element) => getComputedStyle(element).maskImage))
		.toBe('none');
});
