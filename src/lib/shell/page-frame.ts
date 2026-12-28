/**
 * Pure route-to-layout contract for the shell's outer `PageFrame`.
 *
 * Isolates outer scrollport behavior, fitted floor classes, and page gutters into
 * four explicit layouts so `AppShell` does not rely on `Card` overrides or fragile
 * `:first-child`/`:last-child` selectors.
 */

export type PageLayout = 'dashboard' | 'canvas' | 'roster' | 'document';

function normalizePathname(pathname: string): string {
	const clean = pathname.split(/[?#]/, 1)[0] ?? '/';
	if (clean.length > 1 && clean.endsWith('/')) return clean.slice(0, -1);
	return clean || '/';
}

/**
 * Maps a route pathname and worksite presence to one of the four shell layouts.
 * Without an active worksite, non-Settings routes render the `NoWorksite` empty
 * document flow instead of a fitted dashboard, canvas, or roster.
 */
export function layoutFor(pathname: string, hasWorksite: boolean): PageLayout {
	const normalized = normalizePathname(pathname);
	if (normalized === '/settings') return 'document';
	if (!hasWorksite) return 'document';
	if (normalized === '/overview') return 'dashboard';
	if (normalized === '/mapping') return 'canvas';
	if (normalized === '/workers') return 'roster';
	return 'document';
}

/** Whether the layout enforces the desktop no-scroll floor (`>= 64rem` × `>= 40rem`). */
export function isNoScrollLayout(layout: PageLayout): boolean {
	return layout === 'dashboard' || layout === 'canvas';
}

/** Whether the layout scrolls its document content beneath the route title. */
export function scrollsUnderTitle(layout: PageLayout): boolean {
	return layout === 'document';
}

/** Viewport (outer scrollport) utility classes for a given `PageLayout`. */
export function viewportClassesFor(layout: PageLayout): string {
	const classes = ['z-0 min-h-0 min-w-0 flex-1 overflow-auto'];
	if (scrollsUnderTitle(layout)) classes.push('shell-scroll-fade');
	if (isNoScrollLayout(layout)) classes.push('no-scroll-enforced surface-no-scroll');
	return classes.join(' ');
}

/**
 * Outer page-frame gutter and height classes matching the established desktop floor
 * geometry (`x=260` Overview support after Overview's `-mx-6` + `px-5`, `x=244` for
 * Workers/Mapping/Configuration/Settings) with an unclipped ancestor chain for
 * `document` sticky controls.
 */
export function frameClassesFor(layout: PageLayout): string {
	switch (layout) {
		case 'dashboard':
			return 'flex min-h-full flex-col pt-3 lg:pt-4 no-scroll-fill';
		case 'canvas':
			return 'flex min-h-full flex-col px-2 pt-3 pb-2 lg:px-4 lg:pt-4 lg:pb-4 lg:pl-(--shell-title-lead) no-scroll-fill mapping-fill';
		case 'roster':
			return 'flex h-full min-h-0 flex-col px-3 pt-3 pb-4 lg:pt-4 lg:pl-0';
		case 'document':
			return 'flex min-h-full flex-col px-4 pt-3 pb-4 lg:pt-4 lg:pl-(--shell-title-lead)';
	}
}
