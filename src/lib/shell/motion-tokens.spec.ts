import { describe, expect, it } from 'vitest';
import { readLayoutCss } from '#lib/testing/layout-css.ts';
import { MOTION_MS, transitionParams } from './motion-tokens.ts';

const css = readLayoutCss();

function token(name: string): string {
	const match = css.match(new RegExp(`${name}:\\s*([^;]+);`));
	if (!match) throw new Error(`layout.css has no ${name}.`);
	return match[1].trim();
}

describe('motion tokens', () => {
	it('keeps the script scale in step with the CSS scale', () => {
		expect(token('--motion-fast')).toBe(`${MOTION_MS.fast}ms`);
		expect(token('--motion-base')).toBe(`${MOTION_MS.base}ms`);
		expect(token('--motion-slow')).toBe(`${MOTION_MS.slow}ms`);
		expect(token('--motion-travel')).toBe(`${MOTION_MS.travel}ms`);
	});

	it('keeps everything but the Overview focus move inside the 150 to 250 ms band', () => {
		for (const ms of [MOTION_MS.fast, MOTION_MS.base]) {
			expect(ms).toBeGreaterThanOrEqual(150);
			expect(ms).toBeLessThanOrEqual(250);
		}
	});

	it('zeroes the duration when motion is reduced', () => {
		expect(transitionParams(MOTION_MS.base, true).duration).toBe(0);
		expect(transitionParams(MOTION_MS.base, false).duration).toBe(MOTION_MS.base);
	});
});
