import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { holdRootAppearance } from './appearance.ts';
import { addAttributes, addWorkers } from './worksite-builder.ts';
import { offCall, onCall } from './calls.ts';

/**
 * Behavioral contract for Wobble's shared UI controls (`src/lib/components/ui/**`,
 * `src/lib/shared/ui/**`) and shell settings-poll recovery. Runs in the fast `ui`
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
	await page.goto('/settings');
	await appReady(page);

	const trigger = page
		.locator('[data-row="about-licences"]')
		.getByRole('button', { name: 'View licenses…' });
	await expect(trigger).toBeVisible();

	for (const reduced of [false, true]) {
		await page.emulateMedia({ reducedMotion: reduced ? 'reduce' : 'no-preference' });
		if (reduced) await holdRootAppearance(page, { motion: 'reduce' });

		await trigger.focus();
		await expect(trigger).toBeFocused();
		await page.keyboard.press('Enter');

		const content = page.locator('[data-slot="dialog-content"]');
		await expect(content).toBeVisible();
		await expect(content).toHaveAttribute('data-state', 'open');

		if (reduced) {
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
		expect(await focusInside()).toBe(true);
		for (let step = 0; step < 3; step += 1) {
			await page.keyboard.press('Tab');
			expect(await focusInside()).toBe(true);
		}
		for (let step = 0; step < 3; step += 1) {
			await page.keyboard.press('Shift+Tab');
			expect(await focusInside()).toBe(true);
		}

		// Escape closes the dialog and returns focus directly to the opener button.
		await page.keyboard.press('Escape');
		await expect(content).toHaveCount(0);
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

test('Settings stale-status banner appears after an aborted poll and clears on recovery', async ({
	page
}) => {
	await page.goto('/overview');
	await appReady(page);

	const staleBanner = page.getByRole('status').filter({ hasText: 'Settings may be out of date' });
	await expect(staleBanner).toHaveCount(0);

	// Fail the next settings poll and trigger an immediate refresh via visibilitychange.
	let aborted = false;
	await onCall(page, 'readSettings', async (route) => {
		if (!aborted) {
			aborted = true;
			await route.abort();
			return;
		}
		await route.continue();
	});

	await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
	await expect(staleBanner).toBeVisible();

	// Remove the abort and trigger recovery: the banner clears once readSettings succeeds.
	await offCall(page, 'readSettings');
	await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
	await expect(staleBanner).toHaveCount(0);
});
