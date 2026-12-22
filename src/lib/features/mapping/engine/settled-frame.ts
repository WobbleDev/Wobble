import { regionsExtent, type Point } from '../layout/graph-layout.ts';
import { headingHeight, labelGap } from './geometry.ts';
import type { WorkerGraphNode } from './graph.ts';

type Rect = { x: number; y: number; width: number; height: number };

/**
 * The resting arrangement's extent in map coordinates, which the framing travels to:
 * the drawn Workers padded for their names, joined with the region outlines when grouped,
 * or the composition's own frame when it moved something.
 */
export function settledFrameOf(input: {
	visibleNodes: readonly WorkerGraphNode[];
	positions: ReadonlyMap<string, Point>;
	baseRadiusFor: (node: WorkerGraphNode) => number;
	grouped: boolean;
	composedFrame: Rect | undefined;
	regions: Parameters<typeof regionsExtent>[0];
}): Rect | undefined {
	const { visibleNodes } = input;
	if (visibleNodes.length === 0) return undefined;

	const widest = Math.max(...visibleNodes.map((node) => input.baseRadiusFor(node)));
	const margin = widest + labelGap;

	// The extent of the drawn Workers only: leaving Isolate, or a change of
	// filters, frames what is drawn rather than the whole arrangement.
	let minX = Infinity;
	let minY = Infinity;
	let maxX = -Infinity;
	let maxY = -Infinity;
	for (const node of visibleNodes) {
		const point = input.positions.get(node.id);
		if (!point) continue;
		minX = Math.min(minX, point.x);
		minY = Math.min(minY, point.y);
		maxX = Math.max(maxX, point.x);
		maxY = Math.max(maxY, point.y);
	}
	if (minX === Infinity) return undefined;

	const dots = {
		x: minX - margin,
		y: minY - margin,
		width: maxX - minX + margin * 2,
		height: maxY - minY + margin * 2
	};
	if (!input.grouped) return dots;

	// A composition frames the extent it built its clearances at.
	if (input.composedFrame) return input.composedFrame;
	const regions = regionsExtent(input.regions, headingHeight);
	if (!regions) return dots;
	const left = Math.min(dots.x, regions.x);
	const top = Math.min(dots.y, regions.y);
	const right = Math.max(dots.x + dots.width, regions.x + regions.width);
	const bottom = Math.max(dots.y + dots.height, regions.y + regions.height);
	return { x: left, y: top, width: right - left, height: bottom - top };
}
