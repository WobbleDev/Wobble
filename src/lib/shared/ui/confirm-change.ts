import { reducedMotion } from '#lib/shell/motion.svelte.ts';
import { MOTION_MS } from '#lib/shell/motion-tokens.ts';

/** Brief local confirmation after a successful refresh. A later edit replaces the pulse. */
export function confirmChange(element: HTMLElement | null | undefined) {
	if (!element?.isConnected || reducedMotion()) return;
	for (const animation of element.getAnimations()) {
		if (animation.id === 'change-saved') animation.cancel();
	}
	element.animate(
		[
			{ backgroundColor: 'color-mix(in oklab, var(--state-success) 17%, transparent)' },
			{ backgroundColor: getComputedStyle(element).backgroundColor }
		],
		{ id: 'change-saved', duration: MOTION_MS.slow, easing: 'ease-out' }
	);
}

/** Confirms every visible table row matching the given worker IDs once, keyed by ID. */
export function confirmWorkerRows(
	container: HTMLElement | null | undefined,
	workerIds: readonly string[]
) {
	if (!container?.isConnected || workerIds.length === 0 || reducedMotion()) return;
	const seen = new Set<string>();
	for (const id of workerIds) {
		if (seen.has(id)) continue;
		seen.add(id);
		const row = container.querySelector<HTMLElement>(`tr[data-worker-id="${CSS.escape(id)}"]`);
		if (row) confirmChange(row);
	}
}
