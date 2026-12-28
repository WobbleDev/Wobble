import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';

test('the main content region paints nothing, so the wash reads continuously past the rail', async ({
	page
}) => {
	await page.setViewportSize({ width: 1280, height: 800 });
	await page.goto('/overview');
	await appReady(page);

	const background = await page
		.locator('#main-content')
		.evaluate((el) => getComputedStyle(el).backgroundColor);
	expect(background).toBe('rgba(0, 0, 0, 0)');
});

test('the shell behaves like a native app: no elastic overscroll, chrome text is not selectable', async ({
	page
}) => {
	await page.setViewportSize({ width: 1280, height: 800 });
	await page.goto('/overview');
	await appReady(page);

	const styles = await page.evaluate(() => ({
		overscroll: getComputedStyle(document.documentElement).overscrollBehaviorY,
		userSelect: getComputedStyle(document.body).userSelect
	}));
	expect(styles).toEqual({ overscroll: 'none', userSelect: 'none' });
});

test('PageFrame preserves desktop floor coordinates and explicit layouts across all five views', async ({
	page
}) => {
	await page.setViewportSize({ width: 1024, height: 640 });

	const routes = [
		{
			path: '/overview',
			layout: 'dashboard',
			locator: '[data-dashboard] > section',
			expectedX: 260
		},
		{
			path: '/workers',
			layout: 'roster',
			locator: '[data-testid="workers-toolbar"]',
			expectedX: 244
		},
		{
			path: '/mapping',
			layout: 'canvas',
			locator: '[data-testid="relationship-map-surface"]',
			expectedX: 244
		},
		{
			path: '/configuration',
			layout: 'document',
			locator: '[data-testid="worksite-card"]',
			expectedX: 244
		},
		{ path: '/settings', layout: 'document', locator: '.settings-page', expectedX: 244 }
	] as const;

	for (const route of routes) {
		await page.goto(route.path);
		await appReady(page);

		const frame = page.locator('[data-page-frame]');
		await expect(frame).toHaveAttribute('data-page-layout', route.layout);
		await expect(page.locator('[data-page-viewport] > [data-slot="card"]')).toHaveCount(0);

		const target = page.locator(route.locator).first();
		await expect(target).toBeVisible();
		const box = (await target.boundingBox())!;
		// On empty Overview, the empty-support card is centered inside the dashboard; check the
		// dashboard's padded content start directly if no workers are seeded.
		const actualX =
			route.path === '/overview'
				? await page.locator('[data-dashboard]').evaluate((el) => {
						const rect = el.getBoundingClientRect();
						const padLeft = parseFloat(getComputedStyle(el).paddingLeft);
						return rect.left + padLeft;
					})
				: box.x;
		expect(Math.abs(actualX - route.expectedX), `${route.path} x=${actualX}`).toBeLessThanOrEqual(
			1
		);
	}
});
