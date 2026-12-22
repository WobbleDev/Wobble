import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';

async function seed(request: import('@playwright/test').APIRequestContext) {
	const ids: string[] = [];
	for (const name of ['French', 'Mandarin']) {
		const created = await request.post('/api/languages', { data: { name } });
		expect(created.ok()).toBeTruthy();
		ids.push((await created.json()).language.id as string);
	}
	const cleared = await request.put('/api/attributes', { data: wireDefinitions([]) });
	expect(cleared.ok()).toBeTruthy();
	for (let index = 0; index < 3; index++) {
		const created = await request.post('/api/workers', {
			data: {
				name: `Worker ${String(index).padStart(2, '0')}`,
				email: '',
				phone: '',
				assessment: 'Unassessed',
				attributes: wireWorkerAttributes({}),
				agitations: [],
				languages: ids,
				relationships: [],
				notes: []
			}
		});
		expect(created.status(), await created.text()).toBe(201);
	}
}

async function settleLayout(page: import('@playwright/test').Page) {
	await page.evaluate(() => document.fonts?.ready ?? Promise.resolve());
	await page.evaluate(
		() =>
			new Promise<void>((resolve) =>
				requestAnimationFrame(() => requestAnimationFrame(() => resolve()))
			)
	);
}

async function settledBox(locator: import('@playwright/test').Locator) {
	const frames = () =>
		locator.evaluate(
			() =>
				new Promise<void>((resolve) =>
					requestAnimationFrame(() => requestAnimationFrame(() => resolve()))
				)
		);
	let previous: { x: number; y: number; width: number; height: number } | null = null;
	let last: { x: number; y: number; width: number; height: number } | null = null;
	for (let attempt = 0; attempt < 10; attempt++) {
		const box = await locator.boundingBox();
		if (!box) {
			previous = null;
			await frames();
			continue;
		}
		last = box;
		if (
			previous &&
			Math.abs(previous.x - box.x) <= 0.5 &&
			Math.abs(previous.y - box.y) <= 0.5 &&
			Math.abs(previous.width - box.width) <= 0.5 &&
			Math.abs(previous.height - box.height) <= 0.5
		) {
			return box;
		}
		previous = box;
		await frames();
	}
	return last!;
}

for (const [width, textSize] of [
	[320, '100'],
	[375, '100'],
	[390, '100'],
	[375, '150']
] as const) {
	test(`at ${width}px, text ${textSize}%, the search sits on its own row and the table scrolls itself`, async ({
		page,
		request
	}) => {
		await seed(request);
		await page.setViewportSize({ width, height: 800 });
		await page.goto('/workers');
		await appReady(page);
		await page.evaluate((size) => (document.documentElement.dataset.textSize = size), textSize);
		await settleLayout(page);

		const search = page.locator('[data-worker-search]');
		const count = page.getByTestId('worker-count');
		const newWorker = page.locator('[data-new-worker-trigger]');
		await expect(search).toBeVisible();
		await expect(count).toBeVisible();
		await expect(newWorker).toBeVisible();
		const [s, c, n] = await Promise.all([
			settledBox(search),
			settledBox(count),
			settledBox(newWorker)
		]);
		expect(s!.x).toBeGreaterThanOrEqual(0);
		expect(s!.x + s!.width).toBeLessThanOrEqual(width);
		expect(c!.x).toBeGreaterThanOrEqual(0);
		expect(c!.x + c!.width).toBeLessThanOrEqual(width);
		// 4.03: below 30rem, search sits on line one and actions (including New Worker) sit on line two.
		expect(n!.y).toBeGreaterThanOrEqual(s!.y + s!.height - 1);
		expect(n!.x).toBeGreaterThanOrEqual(0);
		expect(n!.x + n!.width).toBeLessThanOrEqual(width);

		await search.fill('Worker 01');
		await expect(page.getByTestId('worker-count')).toBeVisible();
		// The filtered layout can settle a frame or two after the count appears.
		await expect
			.poll(() =>
				page.evaluate(
					() => document.documentElement.scrollWidth - document.documentElement.clientWidth
				)
			)
			.toBeLessThanOrEqual(0);
	});
}

test('chips stay distinct from normal, hovered and checked rows in both themes and increased contrast', async ({
	page,
	request
}) => {
	await seed(request);
	await page.setViewportSize({ width: 1280, height: 800 });
	await page.goto('/workers');
	await appReady(page);

	const row = page.getByRole('row').filter({ hasText: 'Worker 01' });
	const chip = row.getByText('French', { exact: true }).first();
	const gap = () =>
		page.evaluate(
			([r, c]) => {
				const rowEl = document.querySelector(r) as HTMLElement;
				const cell = rowEl.querySelector('td:not([data-pin])') as HTMLElement;
				const chipEl = rowEl.querySelector(c) as HTMLElement;
				return [getComputedStyle(cell).backgroundColor, getComputedStyle(chipEl).backgroundColor];
			},
			['tbody tr[data-worker-id]:nth-child(2)', 'span.bg-inset']
		);
	for (const [dark, contrast] of [
		[false, 'off'],
		[true, 'off'],
		[false, 'on'],
		[true, 'on']
	] as const) {
		await page.evaluate(
			([d, c]) => {
				document.documentElement.classList.toggle('dark', d);
				document.documentElement.dataset.contrast = c;
			},
			[dark, contrast] as const
		);
		await expect(chip).toBeVisible();
		// The chip reads as a tonal fill now, without the old dark ring.
		await expect(chip).toHaveCSS('box-shadow', 'none');
		const [rowBg, chipBg] = await gap();
		expect(chipBg).not.toBe(rowBg);
		await row.hover();
		const [hoverBg, chipHover] = await gap();
		expect(chipHover).not.toBe(hoverBg);
		await row.getByRole('checkbox').check();
		const [checkedBg, chipChecked] = await gap();
		expect(chipChecked).not.toBe(checkedBg);
		await row.getByRole('checkbox').uncheck();
	}
});
