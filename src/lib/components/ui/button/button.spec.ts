import { render } from 'svelte/server';
import { expect, it } from 'vitest';
import { Button, buttonVariants, type ButtonTarget } from './index.ts';

it('keeps the default button free of responsive minimums', () => {
	expect(buttonVariants()).toBe(
		buttonVariants({ variant: 'default', size: 'default', tapTarget: undefined })
	);
	expect(buttonVariants()).not.toContain('min-h-');
});

const targets = [
	['regular', 'md:min-h-9'],
	['compact', 'md:min-h-8'],
	['control', 'md:min-h-(--control-h)'],
	['wideCompact', 'lg:min-h-8']
] as const satisfies readonly [ButtonTarget, string][];

it.each(targets)('sets the %s responsive minimum', (tapTarget, desktop) => {
	const classes = buttonVariants({ tapTarget }).split(' ');
	expect(classes.filter((name) => name.includes('min-h-'))).toEqual([
		'min-h-tap',
		desktop,
		'coarse:min-h-tap'
	]);
});

it('allows class overrides and forwards the native anchor target independently', () => {
	const { body } = render(Button, {
		props: { href: '#details', target: '_blank', tapTarget: 'regular', class: 'md:min-h-12' }
	});
	expect(body).toContain('target="_blank"');
	expect(body).toContain('min-h-tap');
	expect(body).toContain('md:min-h-12');
	expect(body).not.toContain('md:min-h-9');
	expect(body).not.toContain('tapTarget');
});
