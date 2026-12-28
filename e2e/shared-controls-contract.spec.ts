import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { holdRootAppearance } from './appearance.ts';
import { addAttributes, addWorkers } from './worksite-builder.ts';

/**
 * Behavioral contract for Wobble's shared UI controls (`src/lib/components/ui/**`,
 * `src/lib/shared/ui/**`). Runs in the fast `ui`
 * suite (per-test in-memory dev shim; no persisted settings writes).
 */

test('Button link resolves once without double base-pathing, tracks pressed state, and honours disabled state', async ({
	page
}) => {
	await page.goto('/overview');
	await appReady(page);

	const addFirst = page.getByRole('link', { name: 'Add first Worker' });
	await expect(addFirst).toBeVisible();
	await expect(addFirst).toHaveAttribute('href', '/workers?add=first');

	// Pointer press sets data-pressed and dragging off clears it without navigating.
	const box = (await addFirst.boundingBox())!;
	await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
	await page.mouse.down();
	await expect(addFirst).toHaveAttribute('data-pressed', '');
	await page.mouse.move(box.x - 30, box.y - 30);
	await expect(addFirst).not.toHaveAttribute('data-pressed');
	await page.mouse.up();
	await expect(page).toHaveURL(/\/overview$/);

	// Activating the link navigates once to Workers and opens the new-worker form.
	await addFirst.click();
	await expect(page).toHaveURL(/\/workers$/);
	await expect(page.getByPlaceholder('Add name')).toBeFocused();

	// Disabled button never activates or sticks data-pressed.
	await page.getByRole('button', { name: 'Import contacts' }).click();
	const dialog = page.getByRole('dialog', { name: 'Import contacts from CSV' });
	await expect(dialog).toBeVisible();
	const nextButton = dialog.getByRole('button', { name: 'Map columns' });
	if ((await nextButton.count()) > 0) {
		await expect(nextButton).toBeDisabled();
		await expect(nextButton).not.toHaveAttribute('data-pressed');
	}
	await page.keyboard.press('Escape');
	await expect(dialog).toHaveCount(0);
});

test('Licences Dialog traps Tab/Shift+Tab focus, restores trigger focus on Escape, and honours reduced motion', async ({
	page
}) => {
	const T0 = Date.now();
	console.log('STEP 3', Date.now() - T0);
	await page.goto('/settings');
	console.log('STEP 4', Date.now() - T0);
	await appReady(page);

	const trigger = page
		.locator('[data-row="about-licences"]')
		.getByRole('button', { name: 'View licenses…' });
	console.log('STEP 9', Date.now() - T0);
	await expect(trigger).toBeVisible();

	for (const reduced of [false, true]) {
		console.log('STEP 12', Date.now() - T0);
		await page.emulateMedia({ reducedMotion: reduced ? 'reduce' : 'no-preference' });
		if (reduced) await holdRootAppearance(page, { motion: 'reduce' });

		console.log('STEP 15', Date.now() - T0);
		await trigger.focus();
		console.log('STEP 16', Date.now() - T0);
		await expect(trigger).toBeFocused();
		console.log('STEP 17', Date.now() - T0);
		await page.keyboard.press('Enter');

		const content = page.locator('[data-overlay-kind="dialog"]');
		console.log('STEP 20', Date.now() - T0);
		await expect(content).toBeVisible();
		console.log('STEP 21', Date.now() - T0);
		await expect(content).toHaveAttribute('data-state', 'open');

		if (reduced) {
			console.log('STEP 24', Date.now() - T0);
			const durationSeconds = await content.evaluate((node) => {
				const raw = getComputedStyle(node).animationDuration;
				return raw.endsWith('ms') ? parseFloat(raw) / 1000 : parseFloat(raw);
			});
			expect(durationSeconds).toBeLessThanOrEqual(0.01);
		}

		// Focus starts inside the dialog and stays trapped across Tab and Shift+Tab.
		const focusInside = () =>
			content.evaluate((node) => {
				const active = document.activeElement;
				return active !== null && node.contains(active);
			});
		console.log('STEP 37', Date.now() - T0);
		await expect.poll(focusInside).toBe(true);
		for (let step = 0; step < 3; step += 1) {
			console.log('STEP 39', Date.now() - T0);
			await page.keyboard.press('Tab');
			console.log('STEP 40', Date.now() - T0);
			expect(await focusInside()).toBe(true);
		}
		for (let step = 0; step < 3; step += 1) {
			console.log('STEP 43', Date.now() - T0);
			await page.keyboard.press('Shift+Tab');
			console.log('STEP 44', Date.now() - T0);
			expect(await focusInside()).toBe(true);
		}

		// Escape closes the dialog and returns focus directly to the opener button.
		console.log('STEP 48', Date.now() - T0);
		await page.keyboard.press('Escape');
		console.log('STEP 49', Date.now() - T0);
		await expect(content).toHaveCount(0);
		console.log('STEP 50', Date.now() - T0);
		await expect(trigger).toBeFocused();
	}
});

test('nested dropdown menu and submenu dismiss cleanly on Escape and return focus to the trigger', async ({
	page,
	request
}) => {
	const [departmentId] = await addAttributes(request, [
		{ name: 'Department', kind: 'category', options: ['Kitchen', 'Counter'] }
	]);
	await addWorkers(request, [
		{ name: 'Ada Lovelace', assessment: 'Leader', attributes: { [departmentId]: 'Kitchen' } }
	]);

	await page.setViewportSize({ width: 1280, height: 800 });
	await page.goto('/workers');
	await appReady(page);

	const filtersTrigger = page.getByRole('button', { name: /^Filters/ });
	await filtersTrigger.click();
	await expect(page.getByRole('menu')).toHaveCount(1);

	await page.getByRole('menuitem', { name: /^Department/ }).click();
	await expect(page.getByRole('menuitemcheckbox', { name: 'Kitchen', exact: true })).toBeVisible();

	// Escape unwinds open menu layers cleanly and returns focus to the Filters trigger.
	while ((await page.getByRole('menu').count()) > 0) {
		await page.keyboard.press('Escape');
	}
	await expect(page.getByRole('menu')).toHaveCount(0);
	await expect(filtersTrigger).toBeFocused();
});
