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
	{ floating = false, reduced = false }: { floating?: boolean; reduced?: boolean } = {},
	{ direction }: { direction: 'in' | 'out' | 'both' }
) {
	// A floating region only fades in. Leaving at once matters: picking another Attribute
	// swaps the detail, and an old one fading out beside the new would be two details at once.
	if (floating) {
		return fade(node, transitionParams(MOTION_MS.base, reduced || direction === 'out'));
	}
	return slide(node, transitionParams(MOTION_MS.base, reduced));
}
