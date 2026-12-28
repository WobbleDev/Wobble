import type { Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapReady, waitForSceneReady } from './map.ts';
import collision11 from './fixtures/mapping-label-collision-seed-11.json' with { type: 'json' };
import collisionDotUngrouped from './fixtures/mapping-label-collision-dot-ungrouped.json' with { type: 'json' };
import { onCall } from './calls.ts';

/**
 * A realistic worksite (50 Workers, 3 Departments, 7 Roles, about 85 ties) read
 * on the Canvas 2D surface: worker labels and region labels must not overlap each
 * other and must stay inside the canvas bounds.
 */
test.use({ reducedMotion: 'reduce' });

type Counts = {
	workerOverlaps: number;
	regionOverlaps: number;
	workerRegionOverlaps: number;
	outsideCanvas: number;
	detail: string[];
	names: number;
	regions: number;
};

async function measure(page: Page): Promise<Counts> {
	return page.evaluate(() => {
		type Box = { l: number; t: number; r: number; b: number };
		const box = (el: Element): Box => {
			const r = el.getBoundingClientRect();
			return { l: r.left, t: r.top, r: r.right, b: r.bottom };
		};
		const overlap = (a: Box, b: Box, tol = 1) =>
			Math.min(a.r, b.r) - Math.max(a.l, b.l) > tol &&
			Math.min(a.b, b.b) - Math.max(a.t, b.t) > tol;

		const surface = document.querySelector<HTMLElement>(
			'[data-testid="relationship-map-surface"]'
		)!;
		const bounds = box(surface);

		const names = [...surface.querySelectorAll<HTMLSpanElement>('span[data-node-label]')].map(
			(el) => ({
				id: el.dataset.nodeLabel ?? '',
				text: el.textContent?.trim() ?? '',
				box: box(el)
			})
		);
		const regions = [...surface.querySelectorAll<HTMLSpanElement>('span[data-region-label]')]
			.map((el) => ({
				key: el.dataset.regionLabel ?? '',
				text: el.textContent?.trim() ?? '',
				box: box(el)
			}))
			.filter((entry) => entry.box.r > entry.box.l);

		let workerOverlaps = 0;
		let regionOverlaps = 0;
		let workerRegionOverlaps = 0;
		let outsideCanvas = 0;
		const detail: string[] = [];

		for (let i = 0; i < names.length; i += 1) {
			const a = names[i];
			if (
				a.box.l < bounds.l - 1 ||
				a.box.r > bounds.r + 1 ||
				a.box.t < bounds.t - 1 ||
				a.box.b > bounds.b + 1
			) {
				outsideCanvas += 1;
				detail.push(`outside:worker:${a.text}`);
			}
			for (let j = i + 1; j < names.length; j += 1) {
				if (overlap(a.box, names[j].box)) {
					workerOverlaps += 1;
					detail.push(`worker:${a.text}/${names[j].text}`);
				}
			}
			for (const region of regions) {
				if (overlap(a.box, region.box)) {
					workerRegionOverlaps += 1;
					detail.push(`worker-region:${a.text}/${region.text}`);
				}
			}
		}

		for (let i = 0; i < regions.length; i += 1) {
			const a = regions[i];
			if (
				a.box.l < bounds.l - 1 ||
				a.box.r > bounds.r + 1 ||
				a.box.t < bounds.t - 1 ||
				a.box.b > bounds.b + 1
			) {
				outsideCanvas += 1;
				detail.push(`outside:region:${a.text}`);
			}
			for (let j = i + 1; j < regions.length; j += 1) {
				if (overlap(a.box, regions[j].box)) {
					regionOverlaps += 1;
					detail.push(`region:${a.text}/${regions[j].text}`);
				}
			}
		}

		return {
			workerOverlaps,
			regionOverlaps,
			workerRegionOverlaps,
			outsideCanvas,
			detail,
			names: names.length,
			regions: regions.length
		};
	});
}

async function checkStates(page: Page, deptId: string, roleId: string): Promise<void> {
	const states = {
		ungrouped: '/mapping',
		grouped: `/mapping?group=${deptId}`,
		subgrouped: `/mapping?group=${deptId}&sub=${roleId}`
	};
	for (const [state, url] of Object.entries(states)) {
		await page.goto(url);
		await waitForMapReady(page);
		await waitForSceneReady(page);
		await expect(page.locator('button[data-node-id]')).toHaveCount(50);
		const counts = await settled(() => measure(page));
		await test.info().attach(`label-collisions-${state}.json`, {
			body: JSON.stringify(counts, null, 2),
			contentType: 'application/json'
		});
		expect
			.soft(counts.workerOverlaps, `${state} worker overlaps: ${counts.detail.join(', ')}`)
			.toBe(0);
		expect
			.soft(counts.regionOverlaps, `${state} region overlaps: ${counts.detail.join(', ')}`)
			.toBe(0);
		expect
			.soft(
				counts.workerRegionOverlaps,
				`${state} worker/region overlaps: ${counts.detail.join(', ')}`
			)
			.toBe(0);
		expect
			.soft(counts.outsideCanvas, `${state} outside canvas: ${counts.detail.join(', ')}`)
			.toBe(0);
	}
}

test(`captured seed ${collision11.seedValue} names clear region headings and stay inside canvas`, async ({
	page
}) => {
	await page.setViewportSize({ width: 1280, height: 800 });
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: collision11.dataset, edit: null } })
	);
	await checkStates(page, collision11.deptId, collision11.roleId);
});

test(`captured dot overlap ${collisionDotUngrouped.seedValue} Free labels stay non-overlapping inside canvas`, async ({
	page
}) => {
	await page.setViewportSize({ width: 1280, height: 800 });
	await onCall(page, 'loadDataset', (route) =>
		route.fulfill({ json: { value: collisionDotUngrouped.dataset, edit: null } })
	);
	await page.goto('/mapping');
	await waitForMapReady(page);
	await waitForSceneReady(page);
	const counts = await settled(() => measure(page));
	expect(counts.names, 'names are shown').toBeGreaterThan(0);
	expect(counts.workerOverlaps, counts.detail.join(', ')).toBe(0);
	expect(counts.outsideCanvas, counts.detail.join(', ')).toBe(0);
});
