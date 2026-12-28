import type { Page } from '@playwright/test';

type Rect = { left: number; top: number; right: number; bottom: number };

export type NameReading = {
	scale: number;
	camera: string;
	layoutCanvas: string | null;
	usable: Rect;
	chrome: { id: string; box: Rect }[];
	names: { id: string; text: string; box: Rect }[];
};

/** The names standing on the map, in screen pixels, with the canvas they must fit inside. */
export async function readNames(page: Page): Promise<NameReading> {
	return page.evaluate(async () => {
		// A camera written this task can still read back stale from the screen matrix.
		await new Promise<void>((done) =>
			requestAnimationFrame(() => requestAnimationFrame(() => done()))
		);
		const surface = document.querySelector<HTMLElement>(
			'[data-testid="relationship-map-surface"]'
		)!;
		const zoom = Number(surface.dataset.cameraZoom ?? '1');
		const camX = Number(surface.dataset.cameraX ?? '0');
		const camY = Number(surface.dataset.cameraY ?? '0');
		const rectOf = (element: Element): Rect => {
			const { left, top, right, bottom } = element.getBoundingClientRect();
			return { left, top, right, bottom };
		};
		// The outer card includes both legend rows and the toolbar at compact widths.
		// Use the element that actually clips the drawing, at every density.
		const canvas = rectOf(surface);
		const strip = document.querySelector('[data-testid="mapping-control-strip"]');
		const stripBox = strip ? rectOf(strip) : undefined;
		return {
			scale: zoom,
			camera: [zoom, camX, camY].map((value) => value.toFixed(3)).join(','),
			layoutCanvas: `${Math.round(canvas.right - canvas.left)}x${Math.round(canvas.bottom - canvas.top)}`,
			// The strip floats over the top edge; below `lg` it is in flow and still above the map.
			usable: { ...canvas, top: Math.max(canvas.top, stripBox?.bottom ?? canvas.top) },
			chrome: ['mapping-bottom-bar', 'mapping-dot-key'].flatMap((testId) => {
				const element = document.querySelector(`[data-testid="${testId}"]`);
				if (!element) return [];
				const box = rectOf(element);
				return box.top < canvas.bottom && box.bottom > canvas.top ? [{ id: testId, box }] : [];
			}),
			names: [...surface.querySelectorAll<HTMLElement>('[data-node-label]')].map((label) => ({
				id: label.dataset.nodeLabel!,
				text: label.textContent?.trim() ?? '',
				box: rectOf(label)
			}))
		};
	});
}

/** Names not wholly inside the usable canvas, or standing under the floating chrome. */
export function clippedNames(reading: NameReading, tolerancePx = 1): string[] {
	const { usable } = reading;
	return reading.names.flatMap(({ text, box }) => {
		const outside =
			box.left < usable.left - tolerancePx ||
			box.right > usable.right + tolerancePx ||
			box.top < usable.top - tolerancePx ||
			box.bottom > usable.bottom + tolerancePx;
		// The chrome is reserved with a screen-pixel gap, so a name resting against its edge can
		// land a fraction of a pixel under it once the layer's transform rounds: allow the same
		// tolerance the canvas edge gets, and still catch a name placed properly under the chrome.
		const covered = reading.chrome.some(
			({ box: c }) =>
				box.left < c.right - tolerancePx &&
				box.right > c.left + tolerancePx &&
				box.top < c.bottom - tolerancePx &&
				box.bottom > c.top + tolerancePx
		);
		return outside || covered ? [text] : [];
	});
}
