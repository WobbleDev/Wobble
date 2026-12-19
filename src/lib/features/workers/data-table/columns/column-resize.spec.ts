import { describe, expect, it } from 'vitest';
import { resizeColumns } from './column-resize.ts';
import { createColumnResize } from './column-resize.svelte.ts';

const columns = [
	{ id: 'name', width: 120, min: 96 },
	{ id: 'language', width: 240, min: 140 },
	{ id: 'trade', width: 160, min: 130 }
];

describe('resizing a Workers column', () => {
	it('borrows from the neighbour down to its readable minimum, then scrolls', () => {
		expect(resizeColumns(columns, 'language', 50, 520)).toMatchObject({
			widths: { name: 120, language: 290, trade: 130 },
			total: 540
		});
		expect(resizeColumns(columns, 'language', -200, 520)).toMatchObject({
			widths: { name: 120, language: 140, trade: 260 },
			total: 520
		});
	});
	it('does not let a pinned name cover the entire scrollport', () => {
		expect(resizeColumns(columns, 'name', 1000, 520)?.widths.name).toBeLessThan(260);
	});
	it('restores the original widths on cancellation, without drag drift', () => {
		const controls = createColumnResize({ measure: () => ({ columns, edge: 360, frame: 520 }) });
		controls.begin('language', 30);
		controls.move(100);
		expect(controls.guide).toBe(430);
		controls.move(30);
		expect(controls.sizes?.widths.language).toBe(240);
		controls.finish(true);
		expect(controls.sizes).toBeNull();
		expect(controls.guide).toBeNull();
	});
});
