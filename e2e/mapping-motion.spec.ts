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

/** From the last frame in which a dot moved to the map at rest, no name moves more than 1 px. */
function expectNoJumpAtTheEnd(seen: Frame[]) {
	const rest = seen.at(-1)!;
	const last = seen.findLastIndex((frame) => farthest(frame.dots, rest.dots) > 0.01);
	expect(last).toBeGreaterThan(5);
	expect(Object.keys(seen[last]!.names).sort()).toEqual(Object.keys(rest.names).sort());
	for (const [id, at] of Object.entries(rest.names)) {
		const off = Math.hypot(seen[last]!.names[id]!.x - at.x, seen[last]!.names[id]!.y - at.y);
		if (off < 1) continue;
		const path = [0, 1, 6, 13, 20, 24, last - 1, last, last + 1, last + 2, seen.length - 1].map(
			(i) => {
				const f = seen[i];
				const n = f?.names[id];
				const d = f?.dots[id];
				return n && d
					? `${i}:${Math.round(n.x - d.x)},${Math.round(n.y - d.y)}@${Math.round(d.x)},${Math.round(d.y)}`
					: `${i}:none`;
			}
		);
		console.log(
			'JUMP',
			id.slice(0, 8),
			'last',
			last,
			'off',
			Math.round(off),
			id === selected ? 'selected' : '',
			path.join(' ')
		);
	}
	expect(farthest(seen[last]!.names, rest.names)).toBeLessThan(1);
}

/** Each name's place beside its own dot. */
const beside = ({ dots, names }: Frame): Record<string, Mark> =>
	Object.fromEntries(
		Object.entries(names).map(([id, name]) => [
			id,
			{ ...name, x: name.x - dots[id]!.x, y: name.y - dots[id]!.y }
		])
	);

test('Isolate fades the rest of the map out and in with the camera', async ({ page }) => {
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
		expectNoJumpAtTheEnd(seen);
	}
	// A name that stays keeps its side of its dot as the move begins.
	expect(farthest(beside(whole), beside(entering[0]!))).toBeLessThan(1);
	expect(farthest(beside(part), beside(leaving[0]!))).toBeLessThan(1);
	expect(farthest(leaving.at(-1)!.dots, whole.dots)).toBeLessThan(0.1);
});

test('nothing travels or fades when motion is reduced', async ({ page }) => {
	const map = await open(page, 'reduce');
	await select(page);
	for (let time = 0; time < 2; time += 1) {
		const seen = await record(page, () => isolate(page).dispatchEvent('click', { detail: 1 }), 45);
		expect(seen[0]).toEqual(seen.at(-1));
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
