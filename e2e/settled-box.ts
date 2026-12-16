import type { Locator } from '@playwright/test';

/**
 * The box of an element that may still be animating into place, read once two reads 50 ms
 * apart agree. Use it before comparing a position that an entrance transition moves.
 */
export async function settledBox(locator: Locator) {
	let last = await locator.boundingBox();
	for (let attempt = 0; attempt < 20; attempt += 1) {
		await locator.page().waitForTimeout(50);
		const next = await locator.boundingBox();
		if (JSON.stringify(next) === JSON.stringify(last)) return next;
		last = next;
	}
	return last;
}
