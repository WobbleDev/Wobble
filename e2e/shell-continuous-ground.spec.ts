import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { holdRootAppearance } from './appearance.ts';
import { settledBox } from './settled-box.ts';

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
			locator: '[data-dashboard] > section'
		},
		{
			path: '/workers',
			layout: 'roster',
			locator: '[data-testid="workers-toolbar"]'
		},
		{
			path: '/mapping',
			layout: 'canvas',
			locator: '[data-testid="relationship-map-surface"]'
		},
		{
			path: '/configuration',
			layout: 'document',
			locator: '[data-testid="worksite-card"]'
		},
		{ path: '/settings', layout: 'document', locator: '.settings-page' }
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
		const title = (await page.getByRole('heading', { level: 1 }).first().boundingBox())!;
		expect(Math.abs(actualX - 244), `${route.path} x=${actualX}`).toBeLessThanOrEqual(1);
		expect(Math.abs(actualX - title.x), `${route.path} title alignment`).toBeLessThanOrEqual(1);
	}
});

test('centralized rail and header spacing tokens hold 212px rail at x=16 and title at x=244 and scale with density', async ({
	page
}) => {
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/overview');
	await appReady(page);

	const rail = page.locator('[data-slot="sidebar-inner"]');
	const title = page.getByRole('heading', { name: 'Overview', level: 1 });

	const measure = async () => ({
		rail: (await settledBox(rail))!,
		title: (await settledBox(title))!
	});

	// Standard 100%: 15rem (240px) track, 1rem (16px) leading inset, 0.75rem (12px) trailing -> 212px card, title at x=244.
	const standard = await measure();
	expect(Math.abs(standard.rail.x - 16)).toBeLessThanOrEqual(1);
	expect(Math.abs(standard.rail.width - 212)).toBeLessThanOrEqual(1);
	expect(Math.abs(standard.title.x - 244)).toBeLessThanOrEqual(1);

	// Compact (0.9375x) and Comfortable (1.0625x) scale rail and title lead together via rem tokens.
	await holdRootAppearance(page, { density: 'compact', motion: 'reduce' });
	const compact = await measure();
	expect(compact.rail.width).toBeLessThan(standard.rail.width);
	expect(compact.title.x).toBeLessThan(standard.title.x);

	await holdRootAppearance(page, { density: 'comfortable', motion: 'reduce' });
	const comfortable = await measure();
	expect(comfortable.rail.width).toBeGreaterThan(standard.rail.width);
	expect(comfortable.title.x).toBeGreaterThan(standard.title.x);
});
