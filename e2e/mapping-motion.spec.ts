/**
 * The map's movement, one 16 ms frame at a time: the first reveal, a change of Relationships, and
 * Isolate in and out. The page's clock is stepped, so a slow machine sees the same frames.
 */
import type { Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from './map.ts';
import free from './fixtures/mapping-reset-zoom-free.json' with { type: 'json' };

const { dataset } = free;

const surface = (page: Page) => page.getByTestId('relationship-map-surface');
const isolate = (page: Page) =>
	page.getByTestId('relationship-map-canvas').getByRole('button', { name: 'Isolate', exact: true });
/** Has Relationships, so Isolate draws a part of the map. */
const selected = dataset.workers[8]!.id;

type Mark = { x: number; y: number; opacity: number };
type Frame = { dots: Record<string, Mark>; names: Record<string, Mark>; reveal: number };

/** Where every dot and name is on screen, and how solid it is. */
function read(page: Page): Promise<Frame> {
	return surface(page).evaluate((root) => {
		const marks = (selector: string, id: string, solid: (mark: Element) => Element | null) =>
			Object.fromEntries(
				[...root.querySelectorAll(selector)].map((mark) => {
					const { x, y, width, height } = mark.getBoundingClientRect();
					const { opacity } = (solid(mark) as SVGElement).style;
					return [
						mark.getAttribute(id)!,
						{ x: x + width / 2, y: y + height / 2, opacity: Number(opacity) }
					];
				})
			);
		const layer = root.querySelector('[data-testid="relationship-map-layer"]')!;
		return {
			dots: marks('circle[data-hit-for]', 'data-hit-for', (mark) => mark.parentElement),
			names: marks('text[data-node-label]', 'data-node-label', (mark) => mark),
			reveal: Number((layer.firstElementChild as SVGElement).style.opacity)
		};
	});
}

/** Runs one change, then reads every frame until well after it is over. */
async function record(page: Page, change: () => Promise<unknown>, frames = 40): Promise<Frame[]> {
	await change();
	const seen: Frame[] = [];
	for (let count = 0; count < frames; count += 1) {
		await page.clock.runFor(16);
		seen.push(await read(page));
	}
	return seen;
}

/** The farthest any mark in both frames is from where the other has it. */
function farthest(from: Record<string, Mark>, to: Record<string, Mark>): number {
	return Math.max(
		0,
		...Object.keys(from)
			.filter((id) => to[id])
			.map((id) => Math.hypot(from[id]!.x - to[id]!.x, from[id]!.y - to[id]!.y))
	);
}

async function open(page: Page, motion: 'reduce' | 'no-preference') {
	let served = structuredClone(dataset);
	await page.emulateMedia({ reducedMotion: motion });
	await page.setViewportSize({ width: 1280, height: 860 });
	await page.route('**/api/dataset', (route) => route.fulfill({ json: served }));
	await page.clock.install();
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await page.clock.pauseAt(new Date(Date.now() + 60_000));
	return {
		/**
		 * A sync cuts every tie of the first `count` Workers, so the map is arranged again. The same
		 * Workers stay on it: a change of who is shown does not glide to the end (#489).
		 */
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
			// One frame at a time, so the glide is caught at its start.
			await expect(async () => {
				await page.clock.runFor(16);
				expect(await surface(page).getAttribute('data-scene-revision')).not.toBe(before);
			}).toPass({ intervals: [20], timeout: 15_000 });
		}
	};
}

async function select(page: Page) {
	await page.locator(`g[data-node-id="${selected}"]`).dispatchEvent('click', { detail: 1 });
	await expect(isolate(page)).toBeVisible();
	await page.clock.runFor(1500);
}

test('the first reveal does not play when motion is reduced', async ({ page }) => {
	await page.emulateMedia({ reducedMotion: 'reduce' });
	await page.route('**/api/dataset', (route) => route.fulfill({ json: dataset }));
	await page.clock.install();
	await page.goto('/mapping', { waitUntil: 'commit' });
	await page.clock.pauseAt(new Date(Date.now() + 1000));
	await expect(async () => {
		await page.clock.runFor(16);
		expect(await surface(page).getAttribute('data-map-settled', { timeout: 100 })).toBe('true');
	}).toPass({ intervals: [10], timeout: 30_000 });
	// The reveal would begin a frame or two after the map is ready, so every frame is read.
	for (let count = 0; count < 30; count += 1) {
		expect((await read(page)).reveal).toBe(1);
		await page.clock.runFor(16);
	}
});

for (const touched of [false, true]) {
	test(`the first reveal brings ties and regions up ${touched ? 'until the map is pressed' : 'in 360 ms'}`, async ({
		page
	}) => {
		await page.emulateMedia({ reducedMotion: 'no-preference' });
		await page.route('**/api/dataset', (route) => route.fulfill({ json: dataset }));
		await page.clock.install();
		await page.goto('/mapping', { waitUntil: 'commit' });
		await page.clock.pauseAt(new Date(Date.now() + 1000));
		const seen: number[] = [];
		await expect(async () => {
			await page.clock.runFor(16);
			expect(await surface(page).getAttribute('data-map-settled', { timeout: 100 })).toBe('true');
			expect((await read(page)).reveal).toBeLessThan(1);
		}).toPass({ intervals: [10], timeout: 30_000 });
		for (let count = 0; count < 30; count += 1) {
			if (touched && count === 5)
				await surface(page).dispatchEvent('pointerdown', { pointerId: 1, button: 0 });
			await page.clock.runFor(16);
			seen.push((await read(page)).reveal);
		}
		// It only ever rises, and is over 360 ms after it began, or as soon as the map is pressed.
		expect(seen).toEqual([...seen].sort((a, b) => a - b));
		const done = seen.indexOf(1);
		if (touched) expect(done).toBe(5);
		else {
			expect(done).toBeGreaterThan(10);
			expect(done).toBeLessThan(23);
		}
	});
}

test('dots glide to a new arrangement and names land with them', async ({ page }) => {
	const map = await open(page, 'no-preference');
	const before = await read(page);
	const seen = await record(page, () => map.untie(20));
	const rest = seen.at(-1)!;
	const travel = farthest(before.dots, rest.dots);
	expect(travel).toBeGreaterThan(20);
	// 320 ms: still on the way at 144, there by 352.
	expect(farthest(seen[8]!.dots, rest.dots)).toBeGreaterThan(travel * 0.2);
	expect(farthest(seen[21]!.dots, rest.dots)).toBeLessThan(0.1);
	expectNoJumpAtTheEnd(seen);
});

/**
 * From the last frame in which a dot moved to the map at rest, no name moves more than 1 px.
 * `flips` names may change to the other side of their dot instead: WebKit does that to one when
 * the Isolate camera stops, as the canvas did before the motion moved out of it (#503).
 */
function expectNoJumpAtTheEnd(seen: Frame[], flips = 0) {
	const rest = seen.at(-1)!;
	const last = seen.findLastIndex((frame) => farthest(frame.dots, rest.dots) > 0.01);
	expect(last).toBeGreaterThan(5);
	// A name that has all but faded out is still on the map until the move ends.
	const solid = ({ names }: Frame) => Object.keys(names).filter((id) => names[id]!.opacity > 0.01);
	expect(solid(seen[last]!).sort()).toEqual(solid(rest).sort());
	const moved = Object.keys(rest.names).filter(
		(id) => farthest({ [id]: seen[last]!.names[id]! }, { [id]: rest.names[id]! }) >= 1
	);
	expect(moved.length).toBeLessThanOrEqual(flips);
	const before = beside(seen[last]!);
	const after = beside(rest);
	for (const id of moved) {
		// The same distance from its dot, on the other side.
		expect(Math.abs(before[id]!.x + after[id]!.x)).toBeLessThan(2);
		expect(Math.abs(before[id]!.y - after[id]!.y)).toBeLessThan(1);
	}
}

/** Each name's place beside its own dot. */
const beside = ({ dots, names }: Frame): Record<string, Mark> =>
	Object.fromEntries(
		Object.entries(names).map(([id, name]) => [
			id,
			{ ...name, x: name.x - dots[id]!.x, y: name.y - dots[id]!.y }
		])
	);

test('Isolate fades the rest of the map out and in with the camera', async ({
	page,
	browserName
}) => {
	await open(page, 'no-preference');
	await select(page);
	const toggle = () => isolate(page).dispatchEvent('click', { detail: 1 });
	const whole = await read(page);
	const entering = await record(page, toggle);
	const part = entering.at(-1)!;
	const others = Object.keys(whole.dots).filter((id) => !part.dots[id]);
	expect(others.length).toBeGreaterThan(5);
	const leaving = await record(page, toggle);

	for (const [seen, from, to] of [
		[entering, whole, undefined],
		[leaving, undefined, whole]
	] as const) {
		// 420 ms: every dot is drawn throughout, part-way faded in the middle.
		for (const id of others) {
			expect(seen[0]!.dots[id]!.opacity).toBeCloseTo(from?.dots[id]!.opacity ?? 0, 1);
			const middle = seen[13]!.dots[id]!.opacity;
			expect(middle).toBeGreaterThan(0.05);
			expect(middle).toBeLessThan(whole.dots[id]!.opacity - 0.05);
			expect(seen[24]!.dots[id]!.opacity).toBeCloseTo(to?.dots[id]!.opacity ?? 0, 1);
		}
		expectNoJumpAtTheEnd(seen, browserName === 'webkit' ? 1 : 0);
	}
	// A name that stays keeps its side of its dot as the move begins.
	expect(farthest(beside(whole), beside(entering[0]!))).toBeLessThan(1);
	expect(farthest(beside(part), beside(leaving[0]!))).toBeLessThan(1);
	expect(farthest(leaving.at(-1)!.dots, whole.dots)).toBeLessThan(0.1);
});

test('Isolate fades the names that come and go, and leaves the ones that stay', async ({
	page
}) => {
	await open(page, 'no-preference');
	await select(page);
	const toggle = () => isolate(page).dispatchEvent('click', { detail: 1 });
	const whole = await read(page);
	const entering = await record(page, toggle);
	const part = entering.at(-1)!;
	const leaving = await record(page, toggle);

	for (const [seen, from, to] of [
		[entering, whole, part],
		[leaving, part, leaving.at(-1)!]
	] as const) {
		const ids = Object.keys({ ...from.names, ...to.names });
		const stays = ids.filter((id) => from.names[id] && to.names[id]);
		const arrives = ids.filter((id) => !from.names[id]);
		// Names on dots that stay on the map, and on dots that go with them.
		const goes = ids.filter((id) => !to.names[id]);
		expect(stays.length).toBeGreaterThan(0);
		expect(
			(seen === entering ? arrives : goes).filter((id) => from.dots[id] && to.dots[id])
		).not.toEqual([]);

		for (const frame of seen)
			for (const id of stays) expect(frame.names[id]!.opacity).toBe(from.names[id]!.opacity);
		for (const [moving, full, early] of [
			[arrives, to, 0],
			[goes, from, 1]
		] as const)
			for (const id of moving) {
				const solid = full.names[id]!.opacity;
				expect(seen[0]!.names[id]!.opacity).toBeCloseTo(early * solid, 1);
				const middle = seen[13]!.names[id]!.opacity;
				expect(middle).toBeGreaterThan(0.05);
				expect(middle).toBeLessThan(solid - 0.05);
				expect(seen.at(-1)!.names[id]?.opacity ?? 0).toBe((1 - early) * solid);
			}
	}
});

test('nothing travels or fades when motion is reduced', async ({ page }) => {
	const map = await open(page, 'reduce');
	await select(page);
	for (let time = 0; time < 2; time += 1) {
		const was = await read(page);
		const seen = await record(page, () => isolate(page).dispatchEvent('click', { detail: 1 }), 45);
		expect(seen[0]).toEqual(seen.at(-1));
		expect(Object.keys(seen[0]!.names)).not.toEqual(Object.keys(was.names));
	}
	// On the map itself, because the camera frames the new arrangement a frame or two later.
	const places = () =>
		surface(page)
			.locator('circle[data-hit-for]')
			.evaluateAll((dots) => dots.map((dot) => [dot.getAttribute('cx'), dot.getAttribute('cy')]));
	const before = await places();
	await map.untie(20);
	const first = await places();
	expect(first).not.toEqual(before);
	await page.clock.runFor(1000);
	expect(await places()).toEqual(first);
});

// Temporary: prints every name opacity per frame. Removed before review.
test('name fade probe', async ({ page, browserName }) => {
	const shots = process.env.PROBE_SHOTS;
	await page.emulateMedia({ reducedMotion: 'no-preference' });
	await page.setViewportSize({ width: 1280, height: 860 });
	await page.route('**/api/dataset', (route) => route.fulfill({ json: dataset }));
	await page.clock.install();
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	await page.clock.pauseAt(new Date(Date.now() + 60_000));
	await page.locator(`g[data-node-id="${dataset.workers[8]!.id}"]`).dispatchEvent('click', {
		detail: 1
	});
	const button = page
		.getByTestId('relationship-map-canvas')
		.getByRole('button', { name: 'Isolate', exact: true });
	await expect(button).toBeVisible();
	await page.clock.runFor(1500);
	const surface = page.getByTestId('relationship-map-surface');
	const read = () =>
		surface.evaluate((root) =>
			Object.fromEntries(
				[...root.querySelectorAll('text[data-node-label]')].map((name) => [
					name.querySelector('title')!.textContent!.replace('Synthetic Worker ', 'W'),
					Number(Number(getComputedStyle(name).opacity).toFixed(2))
				])
			)
		);
	for (const way of ['in', 'out']) {
		const frames = [await read()];
		if (shots) await surface.screenshot({ path: `${shots}/${way}-00.png` });
		await button.dispatchEvent('click', { detail: 1 });
		for (let frame = 1; frame <= 30; frame += 1) {
			await page.clock.runFor(16);
			frames.push(await read());
			if (shots)
				await surface.screenshot({ path: `${shots}/${way}-${String(frame).padStart(2, '0')}.png` });
		}
		const names = [...new Set(frames.flatMap(Object.keys))].sort();
		console.log(`PROBE ${browserName} Isolate ${way}; "-" means not drawn`);
		console.log(`PROBE frame ms | ${names.join(' | ')}`);
		frames.forEach((frame, at) =>
			console.log(
				`PROBE ${at} ${at * 16} | ${names.map((n) => (n in frame ? frame[n]!.toFixed(2) : '-')).join(' | ')}`
			)
		);
		await page.clock.runFor(1000);
	}
});
