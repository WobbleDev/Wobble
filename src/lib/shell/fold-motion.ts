import { fade, slide } from 'svelte/transition';
import { MOTION_MS, transitionParams } from './motion-tokens.ts';

/**
 * The reveal for a folded region, for `transition:fold`. The chevron already turns, so
 * the content moves with it: a height slide where the region sits in the flow, and a
 * plain fade where it floats beside a list (a slide there would fight the measured height
 * the layout reserves for it). Zero duration when motion is reduced.
 */
export function fold(
	node: Element,
	{ floating = false, reduced = false }: { floating?: boolean; reduced?: boolean } = {}
) {
	const params = transitionParams(MOTION_MS.base, reduced);
	return floating ? fade(node, params) : slide(node, params);
}
