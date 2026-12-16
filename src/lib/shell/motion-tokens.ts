import { quintOut, quintInOut } from 'svelte/easing';

/**
 * The motion scale for transitions driven from script (svelte/transition, the Web
 * Animations API, requestAnimationFrame). The CSS side reads the same values from
 * `--motion-*` in fonts-and-theme.css; a spec pins the two together.
 */
export const MOTION_MS = {
	/** A control answering: hover, press, a popover opening. */
	fast: 150,
	/** A surface arriving or leaving: a panel, a bar, a fold. */
	base: 200,
	/** A deliberate reveal. Rare. */
	slow: 320,
	/** The Overview focus move, which carries a card across the screen. */
	travel: 650
} as const;

/** Things that arrive. The same curve as `--ease-out`. */
export const easeOut = quintOut;
/** Things that travel a distance. The same family as `--ease-in-out`. */
export const easeInOut = quintInOut;

/**
 * Parameters for a svelte/transition, with the duration zeroed when motion is reduced.
 * Pass `reducedMotion()` from `motion.svelte.ts` (read it inside a derived so it stays live).
 */
export function transitionParams(
	duration: number,
	reduced: boolean
): { duration: number; easing: typeof quintOut } {
	return { duration: reduced ? 0 : duration, easing: quintOut };
}
