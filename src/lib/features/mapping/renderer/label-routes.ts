import { flatten } from '../solver/route-audit.ts';
import type { RoutedEdge, Vec2 } from '../solver/types.ts';
import { edgeKey } from './geometry.ts';

type Box = [number, number, number, number];
type Line = { edge: RoutedEdge; a: Vec2; b: Vec2; first: number };

// Index solved segments in horizontal bands. Labels are short in height
// even when the text is long. No path sampling is needed on a camera move.
const band = (y: number) => Math.floor(y / 180);

function intersects([x, y]: Vec2, [u, v]: Vec2, [l, t, r, b]: Box) {
	if (Math.max(x, u) < l || Math.min(x, u) > r || Math.max(y, v) < t || Math.min(y, v) > b)
		return false;
	// Remaining separating axis is normal to the line.
	const dx = u - x,
		dy = v - y;
	return (
		Math.abs(dx * (t + b - 2 * y) - dy * (l + r - 2 * x)) <=
		Math.abs(dx) * (b - t) + Math.abs(dy) * (r - l)
	);
}

export class LabelRoutes {
	private bands = new Map<number, Line[]>();
	private counted = new Set<RoutedEdge>();

	constructor(edges: RoutedEdge[]) {
		for (const edge of edges) {
			const [start, control, end] = edge.points;
			if (!start || !control) continue;
			const straight =
				end &&
				edge.points.length === 3 &&
				!edge.is_spline &&
				Math.abs(2 * control[0] - start[0] - end[0]) < 0.01 &&
				Math.abs(2 * control[1] - start[1] - end[1]) < 0.01;
			const points = straight ? [start, end] : flatten(edge);
			for (let i = 1; i < points.length; i++) {
				const a = points[i - 1]!,
					b = points[i]!;
				const first = band(Math.min(a[1], b[1]));
				const last = band(Math.max(a[1], b[1]));
				const line = { edge, a, b, first };
				for (let row = first; row <= last; row++) {
					const lines = this.bands.get(row);
					if (lines) lines.push(line);
					else this.bands.set(row, [line]);
				}
			}
		}
	}

	// Favor open paper. In a crowded spot, keep the worker's own ties
	// legible first. A sampled curve counts once irrespective of its length.
	cost(
		box: Box,
		id: string,
		hidden: ReadonlySet<string>,
		limit: number,
		hiddenEdges?: ReadonlySet<string>
	) {
		const top = band(box[1]),
			bottom = band(box[3]);
		let cost = 0;
		this.counted.clear();
		for (let row = top; row <= bottom; row++) {
			for (const line of this.bands.get(row) ?? []) {
				if (row > top && line.first < row) continue;
				const { edge, a, b } = line;
				if (!intersects(a, b, box) || this.counted.has(edge)) continue;
				if (hidden.has(edge.source) || hidden.has(edge.target)) continue;
				if (hiddenEdges && hiddenEdges.has(edgeKey(edge.source, edge.target))) continue;
				this.counted.add(edge);
				cost += edge.source === id || edge.target === id ? 5 : 1;
				if (cost >= limit) return cost;
			}
		}
		return cost;
	}
}
