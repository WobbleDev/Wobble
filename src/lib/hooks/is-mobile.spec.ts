import { describe, expect, it } from 'vitest';
import {
	COMPACT_BREAKPOINT,
	FIT_HEIGHT_FLOOR,
	FITTED_DESKTOP_QUERY,
	MOBILE_QUERY,
	NARROW_BREAKPOINT,
	SHELL_BREAKPOINT
} from './is-mobile.svelte.ts';
import { readLayoutCss } from '#lib/testing/layout-css.ts';

describe('the responsive tier breakpoints', () => {
	const css = readLayoutCss();

	function cssBreakpoint(name: string): number {
		const token = css.match(new RegExp(`--breakpoint-${name}:\\s*([\\d.]+)rem`));
		expect(token).not.toBeNull();
		return Number.parseFloat(token?.[1] ?? '') * 16;
	}

	it('names three tiers that match the CSS breakpoint tokens', () => {
		expect(cssBreakpoint('sm')).toBe(NARROW_BREAKPOINT);
		expect(cssBreakpoint('md')).toBe(COMPACT_BREAKPOINT);
		expect(cssBreakpoint('lg')).toBe(SHELL_BREAKPOINT);
	});

	it('keeps mobile shell/roster width-only while pairing height with the desktop fit floor', () => {
		expect(MOBILE_QUERY).toBe('(max-width: 1023px)');
		expect(MOBILE_QUERY).not.toContain('height');
		expect(FIT_HEIGHT_FLOOR).toBe(640);
		expect(FITTED_DESKTOP_QUERY).toBe('(min-width: 1024px) and (min-height: 640px)');
		expect(css).toContain('@media (min-width: 64rem) and (min-height: 40rem)');
	});
});
