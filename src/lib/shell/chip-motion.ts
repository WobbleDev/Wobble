import { flip } from 'svelte/animate';
import { fade, scale } from 'svelte/transition';
import { MOTION_MS, transitionParams } from './motion-tokens.ts';

/**
 * The entrance and exit of a chip or list item that comes and goes (a filter chip, a
 * Language or Agitation on a record), for `transition:chip`. It grows in from 92% as it
 * fades, so the eye finds what just arrived, and only fades out, so what left does not
 * appear to shrink into a place it did not come from. Zero duration when motion is
 * reduced.
 */
export function chip(
	node: Element,
	{ reduced = false, duration = MOTION_MS.fast }: { reduced?: boolean; duration?: number } = {},
	{ direction }: { direction: 'in' | 'out' | 'both' }
) {
	const params = transitionParams(duration, reduced);
	return direction === 'out' ? fade(node, params) : scale(node, { start: 0.92, ...params });
}

/** The glide of the siblings that stay when a chip arrives or leaves, for `animate:chipFlip`. */
export function chipFlip(
	node: Element,
	positions: Parameters<typeof flip>[1],
	{ reduced = false }: { reduced?: boolean } = {}
) {
	return flip(node, positions, transitionParams(MOTION_MS.base, reduced));
}
