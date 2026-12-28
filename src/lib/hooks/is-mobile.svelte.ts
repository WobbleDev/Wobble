import { MediaQuery } from 'svelte/reactivity';

// The responsive ladder: three named width tiers, each owned by a surface
// family (see DESIGN.md — the Threshold Ladder Rule). Narrow reflows content,
// Compact releases the touch floor for forms, dialogs, Configuration and
// Mapping options, and Shell is the one structural threshold the navigation rail and
// the Workers table key to. The CSS tokens --breakpoint-sm/md/lg in layout.css must
// match these; a spec test pins all three. Nothing in the Workers table path may
// introduce a threshold other than Shell.
export const NARROW_BREAKPOINT = 640;
export const COMPACT_BREAKPOINT = 768;
export const SHELL_BREAKPOINT = 1024;
export const FIT_HEIGHT_FLOOR = 640;

export const MOBILE_QUERY = `(max-width: ${SHELL_BREAKPOINT - 1}px)`;
export const FITTED_DESKTOP_QUERY = `(min-width: ${SHELL_BREAKPOINT}px) and (min-height: ${FIT_HEIGHT_FLOOR}px)`;

// The Workers table and the shell navigation rail read this width-only tier so
// JavaScript matches Tailwind's `lg:` breakpoint at every viewport height.
export class IsMobile extends MediaQuery {
	constructor() {
		super(MOBILE_QUERY);
	}
}

// Fitted surfaces (such as Overview's chart backdrop) require both the desktop
// width tier and the 640px height floor matching no-scroll.css.
export class IsFittedDesktop extends MediaQuery {
	constructor() {
		super(FITTED_DESKTOP_QUERY);
	}
}
