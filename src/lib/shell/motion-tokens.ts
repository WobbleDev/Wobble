import { quintOut } from 'svelte/easing';

/**
 * The motion scale for transitions driven from script (svelte/transition, the Web
 * Animations API, requestAnimationFrame). The CSS side reads the same values from
 * `--motion-*` in fonts-and-theme.css; a spec pins the two together.
 */
export const MOTION_MS = {
	/** Immediate control feedback: hover, press, selected fill, switch thumb travel. */
	immediate: 100,
	/** A control answering: hover, press, a popover opening. */
	fast: 150,
	/** A disclosure surface: menu, submenu, popover, select, or filter summary chip. */
	disclosure: 180,
	/** A surface arriving or leaving: a panel, a bar, a fold. */
	base: 200,
	/** A deliberate reveal. Rare. */
	slow: 320,
	/** First committed map scene reveal for edges and region fills. */
	reveal: 360,
	/** The Overview focus move, which carries a card across the screen. */
	travel: 480
} as const;

/**
 * Parameters for a svelte/transition on the `--ease-out` curve (quint out), with the duration zeroed when motion is reduced.
 * Pass `reducedMotion()` from `motion.svelte.ts` (read it inside a derived so it stays live).
 */
export function transitionParams(
	duration: number,
	reduced: boolean
): { duration: number; easing: typeof quintOut } {
	return { duration: reduced ? 0 : duration, easing: quintOut };
}
