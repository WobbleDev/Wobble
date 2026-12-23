import type { APIRequestContext, Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { clippedNames, readNames } from './mapping-name-framing.ts';
import { createWorker } from './api.ts';
import { wireDefinitions } from './answer-wire.ts';
import density from './fixtures/mapping-density-clipping.json' with { type: 'json' };
import underKey from './fixtures/mapping-name-under-key.json' with { type: 'json' };

/**
 * The desktop floor: at 1024×640 a dense drawing can run out of clear spots for a
 * resting name, so the desktop contract drops a colliding resting name rather than
 * overprinting it. This pins the rendered no-overprint rule and the hover reveal at the
 * floor, and the Worker details panel's cue for Relationships below the list fold. The drop and
 * fine-search contract itself is pinned by graph-label-placement.spec.ts.
 */
test.use({ reducedMotion: 'reduce' });

const FLOOR = { width: 1024, height: 640 };

/** A small Worksite with one Worker holding seven stored Relationships. */
async function seedSevenRelationships(request: APIRequestContext): Promise<string> {
	// The suite's default Worksite carries Attributes a bare Worker does not answer, so
	// clear them first, as the other Mapping seeds do.
	expect((await request.put('/api/attributes', { data: wireDefinitions([]) })).ok()).toBeTruthy();
	const friends: string[] = [];
	for (let index = 1; index <= 7; index += 1) {
		friends.push(await createWorker(request, { name: `Related ${index}` }));
	}
	return createWorker(request, { name: 'Seven Ties', relationships: friends });
}

async function openDenseFloor(page: Page) {
	await page.setViewportSize(FLOOR);
	// The captured ring is the dense synthetic worksite: sixty Workers in eight clusters.
	await page.route('**/api/dataset', (route) => route.fulfill({ json: density.dataset }));
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await expect(page.locator('svg g[role="button"][data-node-id]')).toHaveCount(60);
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
				a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom,
				`${reading.names[i].text} and ${reading.names[j].text} overprint`
			).toBe(false);
		}
	}

	const dots = await page
		.locator('svg g[role="button"][data-node-id]')
		.evaluateAll((groups) => groups.map((group) => group.getAttribute('data-node-id')!));
	const named = new Set(reading.names.map((name) => name.id));
	const dropped = dots.find((id) => !named.has(id));
	expect(dropped, 'the dense floor does not name every Worker at rest').toBeDefined();
	await page.locator(`circle[data-hit-for="${dropped}"]`).hover();
	await expect(page.locator(`text[data-node-label="${dropped}"]`)).toHaveCount(1);
});

test(`dense grouped ${FLOOR.width}×${FLOOR.height}: a name with no spot clear of the keys is left off, and hover or selection shows it (#303)`, async ({
	page
}) => {
	await page.setViewportSize(FLOOR);
	// A captured ring Worksite in which one resting name has nowhere to stand but under the
	// bottom bar. Which one depends on the Worker ids, so a freshly made Worksite rarely does.
	await page.route('**/api/dataset', (route) => route.fulfill({ json: underKey.dataset }));
	await page.goto(`/mapping?group=${underKey.dataset.attributes[0].id}`);
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	const reading = await settled(() => readNames(page));
	expect(reading.names.length, 'the map draws names').toBeGreaterThan(0);
	expect(clippedNames(reading), 'names clipped or under a key').toEqual([]);

	const id = underKey.leftOffWorkerId;
	const name = page.locator(`text[data-node-label="${id}"]`);
	await expect(name).toHaveCount(0);
	// The legend covers much of this dot, so point at a part of it that shows.
	const point = await page.locator(`circle[data-hit-for="${id}"]`).evaluate((dot) => {
		const box = dot.getBoundingClientRect();
		for (let y = box.top + 1; y < box.bottom; y += 2)
			for (let x = box.left + 1; x < box.right; x += 2)
				if (document.elementFromPoint(x, y) === dot) return { x, y };
		return undefined;
	});
	expect(point, 'some of the dot is reachable by pointer').toBeDefined();
	// PROBE (temporary)
	const reach = await page.locator(`circle[data-hit-for="${id}"]`).evaluate((dot) => {
		const box = dot.getBoundingClientRect();
		const what = (x: number, y: number) => {
			const e = document.elementFromPoint(x, y);
			return e === dot
				? 'DOT'
				: `${e?.tagName} hit=${e?.getAttribute('data-hit-for')?.slice(0, 8) ?? '-'}`;
		};
		const rows: string[] = [];
		for (let y = box.top + 1; y < box.bottom; y += 2) {
			const xs: number[] = [];
			for (let x = box.left + 1; x < box.right; x += 2)
				if (what(x, y) === 'DOT') xs.push(+x.toFixed(2));
			if (xs.length) rows.push(`y=${y.toFixed(2)} x=${xs[0]}..${xs.at(-1)}`);
		}
		return { box: [box.left, box.top, box.width, box.height], rows };
	});
	console.log('PROBE reach', JSON.stringify(reach), 'point', JSON.stringify(point));
	await page.evaluate(() => {
		for (const type of ['pointerover', 'pointermove'])
			addEventListener(
				type,
				(event) => {
					const e = event as PointerEvent;
					const t = e.target as Element;
					console.log(
						'PROBE',
						type,
						e.clientX,
						e.clientY,
						t.tagName,
						t.getAttribute('data-hit-for')
					);
				},
				true
			);
	});
	page.on('console', (m) => m.text().startsWith('PROBE') && console.log(m.text()));
	const tries = [
		['found', point!.x, point!.y],
		['down2', point!.x, point!.y + 2],
		['down4', point!.x, point!.y + 4],
		['rounded', Math.ceil(point!.x) + 1, Math.ceil(point!.y) + 1]
	] as const;
	for (const [label, x, y] of tries) {
		await page.mouse.move(x, y);
		await page.waitForTimeout(400);
		console.log('PROBE try', label, x, y, 'names', await name.count());
		await page.mouse.move(0, 0);
		await page.waitForTimeout(400);
	}
	await page.mouse.move(point!.x, point!.y);
	await expect(name).toHaveCount(1);
	await page.mouse.move(0, 0);
	await expect(name).toHaveCount(0);
	// Selecting from the keyboard: focus alone prints no name, the dot's label carries it.
	await page.locator(`g[role="button"][data-node-id="${id}"]`).focus();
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

	// The cue is only useful if it can be read the moment the card opens: it must sit inside
	// the card's own clipped box and the viewport, with the card unscrolled, and the count
	// must be the rows whose foot the reader cannot fully see.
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
