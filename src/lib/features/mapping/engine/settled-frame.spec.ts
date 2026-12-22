// @module-tag mapping
import { describe, expect, it } from 'vitest';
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
		labelGap: 8,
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
