import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative } from 'node:path';
import { describe, expect, it } from 'vitest';

/**
 * Motion lives on the scale in motion-tokens.ts and fonts-and-theme.css. This spec fails when
 * a new transition names its own duration instead, so the app keeps one feel and one place
 * to change it. A file that must time several things against each other (the Overview focus
 * move and entrance) is listed below with its reason; add to the list only with one.
 */
const choreographed: Record<string, string> = {
	'src/lib/features/overview/bullseye/bullseye-base.svelte':
		'delays the chart 150 ms behind the dashboard slide',
	'src/lib/features/overview/bullseye/bullseye-chart.svelte':
		'the entrance flicker and tie draw, timed against ENTRANCE_ANIMATION_DURATION_MS',
	'src/lib/features/overview/committee-column.svelte':
		'the My Committee beat, timed against the card flight',
	'src/routes/overview/+page.svelte': 'the dashboard returns after the column folds away',
	'src/lib/shell/page-header.svelte': 'the Overview title waits for the card to leave',
	'src/lib/features/mapping/canvas/map-pan-zoom.svelte.ts': 'camera travel in map space',
	'src/lib/features/overview/committee-flight.ts': 'the card flight, same clock as the column',
	'src/lib/shell/motion-tokens.ts': 'the scale itself',
	'src/routes/styles/fonts-and-theme.css': 'the scale itself',
	'src/routes/styles/reduced-motion.css': 'the freeze, which sets durations to ~0',
	'src/app.html': 'the splash, which runs before the app stylesheet loads'
};

function sources(dir: string): string[] {
	return readdirSync(dir).flatMap((name) => {
		const path = join(dir, name);
		if (statSync(path).isDirectory()) {
			return name === 'generated' || name === 'paraglide' ? [] : sources(path);
		}
		return /\.(svelte|css|ts)$/.test(name) && !/\.(spec|test)\.ts$/.test(name) ? [path] : [];
	});
}

/** A duration of 2 ms or more written as a literal where something animates. */
const rawDuration = [
	/\bduration-\d+\b/, // a Tailwind duration class
	/\b(?:transition|animation)(?:-duration)?\s*:[^;]*\b(?:[2-9]|\d{2,})(?:\.\d+)?m?s\b/, // CSS shorthand
	/\bduration:\s*(?:[^,}\n]*\?\s*0\s*:\s*)?\d{2,}/ // a svelte/transition or WAAPI literal
];

describe('motion guard', () => {
	it('keeps raw durations out of the app, apart from the listed choreography', () => {
		const offenders: string[] = [];
		for (const file of sources('src')) {
			const rel = relative('.', file).split('\\').join('/');
			if (rel in choreographed) continue;
			readFileSync(file, 'utf8')
				.split('\n')
				.forEach((line, index) => {
					if (/^\s*(\/\/|\*|\/\*)/.test(line)) return;
					if (rawDuration.some((pattern) => pattern.test(line))) {
						offenders.push(`${rel}:${index + 1}: ${line.trim()}`);
					}
				});
		}
		expect(offenders, 'use --motion-* / MOTION_MS, or list the file with a reason').toEqual([]);
	});

	it('lists only files that exist', () => {
		for (const rel of Object.keys(choreographed)) {
			expect(() => statSync(rel), rel).not.toThrow();
		}
	});
});
