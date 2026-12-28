import { holdRootAppearance } from './appearance.ts';
import { expect, test } from './fixtures.ts';
import { settled, waitForMapInteraction, waitForSceneReady } from './map.ts';
import { seedRelationshipHub } from './mapping-responsiveness.ts';
import { scenario as groupedScenario } from './scenarios/mapping-grouped.ts';

test.use({ reducedMotion: 'reduce' });
test.setTimeout(90_000);

test('navigation rail to Mapping mounts the canvas and finds the worker', async ({
	page,
	request
}) => {
	await seedRelationshipHub(request);
	await page.goto('/overview');
	const mappingTab = page.getByRole('link', { name: 'Mapping', exact: true });
	await expect(mappingTab).toBeVisible();
	await mappingTab.click();
	await expect(page).toHaveURL(/\/mapping$/);
	await expect(page.locator('[data-testid="relationship-map-surface"] canvas')).toBeAttached({
		timeout: 30_000
	});
	const search = page.getByRole('searchbox', { name: 'Find a worker' });
	await expect(search).toBeVisible({ timeout: 30_000 });
	await search.fill('Map Worker 50');
	await expect(page.getByTestId('relationship-map-canvas').getByRole('status')).toContainText(
		'1 match',
		{ timeout: 10_000 }
	);
});

test.describe('narrow enlarged-text Mapping surface', () => {
	test.use({ locale: 'es-MX', reducedMotion: 'reduce' });

	test('keeps a usable drawing surface on direct 400x800 150% load and across resizes', async ({
		page,
		request
	}) => {
		await groupedScenario.build(request);
		await page.setViewportSize({ width: 400, height: 800 });
		await page.addInitScript(() => {
			document.documentElement.dataset.textSize = '150';
		});
		await page.goto(groupedScenario.path);
		await holdRootAppearance(page, { textSize: '150', motion: 'reduce' });
		await waitForMapInteraction(page, 30_000);
		await waitForSceneReady(page, {}, 30_000);
		await expect(page.locator('button[data-node-id]')).toHaveCount(36, { timeout: 30_000 });

		const readSurfaceHeight = () =>
			page
				.getByTestId('relationship-map-surface')
				.evaluate((node) => Math.round(node.getBoundingClientRect().height));

		const initialHeight = await settled(readSurfaceHeight);
		expect(initialHeight).toBeGreaterThanOrEqual(200);

		const stripBox = await page.getByTestId('mapping-control-strip').boundingBox();
		const surfaceBox = await page.getByTestId('relationship-map-surface').boundingBox();
		expect(stripBox).not.toBeNull();
		expect(surfaceBox).not.toBeNull();
		expect(stripBox!.y + stripBox!.height).toBeLessThanOrEqual(surfaceBox!.y + 1);

		await page.setViewportSize({ width: 400, height: 710 });
		expect(await settled(readSurfaceHeight)).toBeGreaterThanOrEqual(200);

		await page.setViewportSize({ width: 1024, height: 640 });
		expect(await settled(readSurfaceHeight)).toBeGreaterThanOrEqual(300);

		await page.setViewportSize({ width: 400, height: 800 });
		expect(await settled(readSurfaceHeight)).toBeGreaterThanOrEqual(200);
		await expect(page.getByTestId('relationship-map-canvas')).toHaveAttribute(
			'data-map-ready',
			'true'
		);
		await expect(page.getByTestId('relationship-map-surface')).toHaveAttribute(
			'data-scene-ready',
			'true'
		);
	});
});
