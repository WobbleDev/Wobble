import { describe, expect, it } from 'vitest';
import {
	frameClassesFor,
	isNoScrollLayout,
	layoutFor,
	scrollsUnderTitle,
	viewportClassesFor,
	type PageLayout
} from './page-frame.ts';

describe('layoutFor', () => {
	it('maps all five primary routes when a worksite is active', () => {
		expect(layoutFor('/overview', true)).toBe('dashboard');
		expect(layoutFor('/mapping', true)).toBe('canvas');
		expect(layoutFor('/workers', true)).toBe('roster');
		expect(layoutFor('/configuration', true)).toBe('document');
		expect(layoutFor('/settings', true)).toBe('document');
	});

	it('falls back to document layout on worksite routes when no worksite exists', () => {
		expect(layoutFor('/overview', false)).toBe('document');
		expect(layoutFor('/mapping', false)).toBe('document');
		expect(layoutFor('/workers', false)).toBe('document');
		expect(layoutFor('/configuration', false)).toBe('document');
		expect(layoutFor('/settings', false)).toBe('document');
	});

	it('handles query strings, hash fragments, trailing slashes, and fallback paths', () => {
		expect(layoutFor('/configuration#sync', true)).toBe('document');
		expect(layoutFor('/settings#about', false)).toBe('document');
		expect(layoutFor('/workers?add=first', true)).toBe('roster');
		expect(layoutFor('/overview/?by=dept', true)).toBe('dashboard');
		expect(layoutFor('/mapping/', true)).toBe('canvas');
		expect(layoutFor('/', true)).toBe('document');
		expect(layoutFor('/unknown', true)).toBe('document');
	});
});

describe('layout capabilities', () => {
	it('marks only dashboard and canvas as no-scroll layouts', () => {
		expect(isNoScrollLayout('dashboard')).toBe(true);
		expect(isNoScrollLayout('canvas')).toBe(true);
		expect(isNoScrollLayout('roster')).toBe(false);
		expect(isNoScrollLayout('document')).toBe(false);
	});

	it('marks only document as scrolling beneath the route title', () => {
		expect(scrollsUnderTitle('document')).toBe(true);
		expect(scrollsUnderTitle('dashboard')).toBe(false);
		expect(scrollsUnderTitle('canvas')).toBe(false);
		expect(scrollsUnderTitle('roster')).toBe(false);
	});
});

describe('viewportClassesFor and frameClassesFor', () => {
	const layouts: PageLayout[] = ['dashboard', 'canvas', 'roster', 'document'];

	it('attaches no-scroll surface classes only to dashboard and canvas viewports', () => {
		expect(viewportClassesFor('dashboard')).toContain('no-scroll-enforced surface-no-scroll');
		expect(viewportClassesFor('canvas')).toContain('no-scroll-enforced surface-no-scroll');
		expect(viewportClassesFor('roster')).not.toContain('no-scroll-enforced');
		expect(viewportClassesFor('document')).not.toContain('no-scroll-enforced');
	});

	it('attaches shell-scroll-fade only to document viewports', () => {
		expect(viewportClassesFor('document')).toContain('shell-scroll-fade');
		expect(viewportClassesFor('dashboard')).not.toContain('shell-scroll-fade');
		expect(viewportClassesFor('canvas')).not.toContain('shell-scroll-fade');
		expect(viewportClassesFor('roster')).not.toContain('shell-scroll-fade');
	});

	it('never clips sticky descendants or card shadows on any layout frame', () => {
		for (const layout of layouts) {
			expect(frameClassesFor(layout), layout).not.toMatch(/\boverflow-(hidden|clip)\b/);
		}
	});

	it('preserves exact desktop inset geometry and canvas/roster height contracts', () => {
		expect(frameClassesFor('dashboard')).toContain('pt-3 lg:pt-4');
		expect(frameClassesFor('dashboard')).not.toMatch(/\b(?:lg:)?p[xbl]-/);
		expect(frameClassesFor('dashboard')).toContain('no-scroll-fill');
		expect(frameClassesFor('canvas')).toContain('lg:pl-(--shell-title-lead)');
		expect(frameClassesFor('canvas')).toContain('mapping-fill');
		expect(frameClassesFor('roster')).toContain('h-full min-h-0');
		expect(frameClassesFor('roster')).toContain('lg:pl-0');
		expect(frameClassesFor('document')).toContain('lg:pl-(--shell-title-lead)');
	});
});
