// @module-tag mapping
import { describe, expect, it } from 'vitest';
import type { ComposerContext } from '../composition/graph-composition-context.ts';
import { frameOf } from '../composition/graph-composition-layout.ts';
import type { GroupRegion } from '../layout/graph-layout.ts';
import { settledFrameOf } from './settled-frame.ts';
import type { WorkerGraphNode } from './graph.ts';

const node = (id: string) => ({ id, name: id }) as unknown as WorkerGraphNode;

describe('settledFrameOf', () => {
	const base = {
		visibleNodes: [node('a'), node('b')],
		positions: new Map([
			['a', { x: 0, y: 0 }],
			['b', { x: 100, y: 50 }]
		]),
		baseRadiusFor: () => 10,
		grouped: false,
		composedFrame: undefined,
		regions: []
	};

	it('pads the dots by the widest radius and the label gap', () => {
		expect(settledFrameOf(base)).toEqual({ x: -18, y: -18, width: 136, height: 86 });
	});

	it('is nothing without drawn Workers', () => {
		expect(settledFrameOf({ ...base, visibleNodes: [] })).toBeUndefined();
	});

	it('uses a composition frame when grouped', () => {
		const composedFrame = { x: 1, y: 2, width: 3, height: 4 };
		expect(settledFrameOf({ ...base, grouped: true, composedFrame })).toEqual(composedFrame);
		expect(settledFrameOf({ ...base, composedFrame })).toEqual({
			x: -18,
			y: -18,
			width: 136,
			height: 86
		});
	});
});

// The canvas frames the map with `settledFrameOf`, the composition with `frameOf`.
describe('the two frame calculations', () => {
	const radii = new Map([
		['a', 6],
		['b', 10]
	]);
	const nodes = [node('a'), node('b')];
	const positions = new Map([
		['a', { x: 0, y: 0 }],
		['b', { x: 100, y: 50 }]
	]);

	// The dots and their names reach furthest left, right and below; a heading reaches
	// furthest above, so the frame shows both the name distance and the heading height.
	const regions = [
		{
			hull: [{ x: 20, y: 0 }],
			labelAt: { x: 20, y: -10, textAnchor: 'middle' },
			subRegions: []
		}
	] as unknown as GroupRegion[];

	it('frame the same dots and headings alike', () => {
		const settled = settledFrameOf({
			visibleNodes: nodes,
			positions,
			baseRadiusFor: (n) => radii.get(n.id)!,
			grouped: true,
			composedFrame: undefined,
			regions
		});
		const ctx = { nodes, params: { radiusFor: (id: string) => radii.get(id)! } };
		const box = frameOf(ctx as unknown as ComposerContext, positions, regions);

		expect(settled).toEqual({
			x: box.left,
			y: box.top,
			width: box.right - box.left,
			height: box.bottom - box.top
		});
		expect(settled).toEqual({ x: -18, y: -25, width: 136, height: 93 });
	});
});
