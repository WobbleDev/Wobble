import type { Point } from '#lib/features/mapping/layout/graph-layout.ts';

export type QualityRelationship = { id: string; source: string; target: string };
export type QualityBody = { id: string; members: readonly string[] };
type QualityFootprint =
	| { kind: 'circle'; x: number; y: number; radius: number }
	| { kind: 'rect'; x: number; y: number; width: number; height: number };

type LayoutQualityInput = {
	positions: ReadonlyMap<string, Point>;
	links: readonly QualityRelationship[];
	/** Bodies are evaluated independently at each level (cluster, group, sub-group). */
	bodies: readonly QualityBody[];
	/** One worker-to-body partition per level. Only ties crossing a level count as outward. */
	outwardPartitions: readonly ReadonlyMap<string, string>[];
	canvas: { width: number; height: number };
	/** Dot radii in map units. Missing radii use 0, so callers must pass drawn radii for scoring. */
	radii?: ReadonlyMap<string, number>;
	/** Extra clearance around dot hulls. */
	bodyPadding?: number;
	/** Clearance a tie must keep from a dot it does not end at. */
	dotClearance?: number;
	/** Actual drawn dot/name footprints in frozen screen coordinates; ties and regions are excluded. */
	footprints?: readonly QualityFootprint[];
	/** Fixed screen-space sampling cell size (default 4px). */
	sampleSize?: number;
};

type LayoutQualityScore = {
	properCrossings: number;
	collinearOverlaps: number;
	longestToMedianRatio: number;
	bodyPassThroughs: number;
	/** Total outward Relationship length in map units. */
	outwardLength: number;
	/** Outward length divided by the Arrangement extent diagonal, invariant under uniform scaling. */
	normalizedOutwardLength: number;
	/** Crossings that land in the outer fifth of either tie, rather than near its middle. */
	endCrossings: number;
	/** Ties that pass through (or within the clearance of) a dot they do not end at. */
	dotHits: number;
	/** The smallest edge-to-edge gap between any two dots. */
	minimumDotGap: number;
	/** The smallest edge-to-edge gap between dots of different top-level bodies. */
	minimumBodyGap: number;
	/** The dots' bounding box area over the canvas area, after scaling the box to fit the canvas. */
	fill: number;
	/** |log(box aspect / canvas aspect)|: 0 when the arrangement has the canvas's shape. */
	aspectError: number;
	usefulCoverage: number;
	largestEmptyPocket: number;
};

type Segment = { id: string; source: string; target: string; a: Point; b: Point; length: number };
const epsilon = 1e-9;

/** Pure, evaluation-only geometry metrics for a settled Arrangement. */
export function scoreLayoutQuality(input: LayoutQualityInput): LayoutQualityScore {
	const segments: Segment[] = input.links.flatMap((link) => {
		const a = input.positions.get(link.source);
		const b = input.positions.get(link.target);
		return a && b
			? [{ id: link.id, source: link.source, target: link.target, a, b, length: distance(a, b) }]
			: [];
	});
	const lengths = segments.map(({ length }) => length).sort((a, b) => a - b);
	const median = lengths.length === 0 ? 0 : medianOfSorted(lengths);
	const longest = lengths.at(-1) ?? 0;
	const ratios = Number.isFinite(longest / (median || (longest ? Number.EPSILON : 1)))
		? longest / (median || (longest ? Number.EPSILON : 1))
		: Number.MAX_VALUE;
	let properCrossings = 0;
	let collinearOverlaps = 0;
	let endCrossings = 0;
	for (let i = 0; i < segments.length; i += 1) {
		for (let j = i + 1; j < segments.length; j += 1) {
			const first = segments[i];
			const second = segments[j];
			if (
				first.source === second.source ||
				first.source === second.target ||
				first.target === second.source ||
				first.target === second.target
			)
				continue;
			const intersection = classifyIntersection(first.a, first.b, second.a, second.b);
			if (intersection === 'cross') {
				properCrossings += 1;
				const [t, u] = crossingParameters(first.a, first.b, second.a, second.b);
				if (Math.min(t, 1 - t, u, 1 - u) < 0.2) endCrossings += 1;
			}
			if (intersection === 'overlap') collinearOverlaps += 1;
		}
	}
	const bodyPassThroughs = countPassThroughs(
		segments,
		input.bodies,
		input.positions,
		input.radii,
		input.bodyPadding ?? 0
	);
	let outwardLength = 0;
	for (const segment of segments) {
		for (const partition of input.outwardPartitions) {
			const aBody = partition.get(segment.source);
			const bBody = partition.get(segment.target);
			if (aBody !== undefined && bBody !== undefined && aBody !== bBody) {
				outwardLength += segment.length;
				break;
			}
		}
	}
	const points = [...input.positions.values()];
	const bounds =
		points.length === 0
			? { width: 0, height: 0 }
			: {
					width: Math.max(...points.map(({ x }) => x)) - Math.min(...points.map(({ x }) => x)),
					height: Math.max(...points.map(({ y }) => y)) - Math.min(...points.map(({ y }) => y))
				};
	const diagonal = Math.hypot(bounds.width, bounds.height);
	const radiusOf = (id: string) => Math.max(0, input.radii?.get(id) ?? 0);
	const clearance = input.dotClearance ?? 4;
	let dotHits = 0;
	for (const segment of segments) {
		for (const [id, centre] of input.positions) {
			if (id === segment.source || id === segment.target) continue;
			if (distanceToSegment(centre, segment.a, segment.b) < radiusOf(id) + clearance) dotHits += 1;
		}
	}
	const entries = [...input.positions];
	const topLevel = input.outwardPartitions[0];
	let minimumDotGap = Infinity;
	let minimumBodyGap = Infinity;
	for (let i = 0; i < entries.length; i += 1) {
		for (let j = i + 1; j < entries.length; j += 1) {
			const [aId, a] = entries[i];
			const [bId, b] = entries[j];
			const gap = distance(a, b) - radiusOf(aId) - radiusOf(bId);
			minimumDotGap = Math.min(minimumDotGap, gap);
			const aBody = topLevel?.get(aId);
			const bBody = topLevel?.get(bId);
			if (aBody !== undefined && bBody !== undefined && aBody !== bBody)
				minimumBodyGap = Math.min(minimumBodyGap, gap);
		}
	}
	const extent = boxOf(input.positions, input.radii);
	const canvasAspect = input.canvas.width / Math.max(input.canvas.height, epsilon);
	const boxAspect = extent.width / Math.max(extent.height, epsilon);
	const coverage = sampleFootprintCoverage(
		input.canvas,
		input.footprints ?? [],
		input.sampleSize ?? 4
	);
	return {
		fill:
			extent.width > 0 && extent.height > 0
				? Math.min(boxAspect / canvasAspect, canvasAspect / boxAspect)
				: 0,
		aspectError:
			extent.width > 0 && extent.height > 0 ? Math.abs(Math.log(boxAspect / canvasAspect)) : 0,
		endCrossings,
		dotHits,
		minimumDotGap: Number.isFinite(minimumDotGap) ? minimumDotGap : 0,
		minimumBodyGap: Number.isFinite(minimumBodyGap) ? minimumBodyGap : 0,
		properCrossings,
		collinearOverlaps,
		longestToMedianRatio: ratios,
		bodyPassThroughs,
		outwardLength,
		normalizedOutwardLength: diagonal > 0 ? outwardLength / diagonal : 0,
		...coverage
	};
}

/** Fixed-grid union measure; region fill and Relationship ink never enter it. */
function sampleFootprintCoverage(
	canvas: { width: number; height: number },
	footprints: readonly QualityFootprint[],
	step: number
): Pick<LayoutQualityScore, 'usefulCoverage' | 'largestEmptyPocket'> {
	if (!footprints.length || !(canvas.width > 0 && canvas.height > 0))
		return { usefulCoverage: 0, largestEmptyPocket: 0 };
	const cell = Math.max(1, step);
	const columns = Math.ceil(canvas.width / cell);
	const rows = Math.ceil(canvas.height / cell);
	const occupied = new Uint8Array(columns * rows);
	for (let row = 0; row < rows; row += 1) {
		for (let column = 0; column < columns; column += 1) {
			const x = (column + 0.5) * cell;
			const y = (row + 0.5) * cell;
			if (
				footprints.some((shape) =>
					shape.kind === 'circle'
						? (x - shape.x) ** 2 + (y - shape.y) ** 2 <= shape.radius ** 2
						: x >= shape.x &&
							x <= shape.x + shape.width &&
							y >= shape.y &&
							y <= shape.y + shape.height
				)
			)
				occupied[row * columns + column] = 1;
		}
	}
	let largestSide = 0;
	const squares = new Uint16Array(occupied.length);
	for (let row = 0; row < rows; row += 1) {
		for (let column = 0; column < columns; column += 1) {
			const index = row * columns + column;
			if (occupied[index]) continue;
			const left = column > 0 ? squares[index - 1] : 0;
			const above = row > 0 ? squares[index - columns] : 0;
			const diagonal = row > 0 && column > 0 ? squares[index - columns - 1] : 0;
			squares[index] = Math.min(left, above, diagonal) + 1;
			largestSide = Math.max(largestSide, squares[index]);
		}
	}
	return {
		usefulCoverage: occupied.reduce((sum, bit) => sum + bit, 0) / occupied.length,
		largestEmptyPocket: largestSide * largestSide * cell * cell
	};
}

function medianOfSorted(values: readonly number[]): number {
	const middle = Math.floor(values.length / 2);
	return values.length % 2 ? values[middle] : (values[middle - 1] + values[middle]) / 2;
}

function distance(a: Point, b: Point): number {
	return Math.hypot(a.x - b.x, a.y - b.y);
}

function distanceToSegment(point: Point, a: Point, b: Point): number {
	const dx = b.x - a.x;
	const dy = b.y - a.y;
	const lengthSquared = dx * dx + dy * dy;
	const t = lengthSquared
		? Math.max(0, Math.min(1, ((point.x - a.x) * dx + (point.y - a.y) * dy) / lengthSquared))
		: 0;
	return distance(point, { x: a.x + t * dx, y: a.y + t * dy });
}

function crossingParameters(a: Point, b: Point, c: Point, d: Point): [number, number] {
	const r = { x: b.x - a.x, y: b.y - a.y };
	const s = { x: d.x - c.x, y: d.y - c.y };
	const denominator = r.x * s.y - r.y * s.x;
	const t = ((c.x - a.x) * s.y - (c.y - a.y) * s.x) / denominator;
	const u = ((c.x - a.x) * r.y - (c.y - a.y) * r.x) / denominator;
	return [t, u];
}

function orient(a: Point, b: Point, c: Point): number {
	return (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
}

function classifyIntersection(
	a: Point,
	b: Point,
	c: Point,
	d: Point
): 'cross' | 'overlap' | 'none' {
	const abC = orient(a, b, c);
	const abD = orient(a, b, d);
	const cdA = orient(c, d, a);
	const cdB = orient(c, d, b);
	if (
		((abC > epsilon && abD < -epsilon) || (abC < -epsilon && abD > epsilon)) &&
		((cdA > epsilon && cdB < -epsilon) || (cdA < -epsilon && cdB > epsilon))
	)
		return 'cross';
	if (Math.abs(abC) > epsilon || Math.abs(abD) > epsilon) return 'none';
	const useX = Math.abs(b.x - a.x) >= Math.abs(b.y - a.y);
	const first = useX ? [a.x, b.x].sort((x, y) => x - y) : [a.y, b.y].sort((x, y) => x - y);
	const second = useX ? [c.x, d.x].sort((x, y) => x - y) : [c.y, d.y].sort((x, y) => x - y);
	return Math.min(first[1], second[1]) - Math.max(first[0], second[0]) > epsilon
		? 'overlap'
		: 'none';
}

function countPassThroughs(
	segments: readonly Segment[],
	bodies: readonly QualityBody[],
	positions: ReadonlyMap<string, Point>,
	radii: ReadonlyMap<string, number> | undefined,
	padding: number
): number {
	let count = 0;
	for (const body of bodies) {
		const memberSet = new Set(body.members);
		const hull = convexHull(
			body.members.flatMap((id) => {
				const centre = positions.get(id);
				if (!centre) return [];
				const radius = Math.max(0, radii?.get(id) ?? 0) + Math.max(0, padding);
				return Array.from({ length: 24 }, (_, index) => {
					const angle = (index / 24) * Math.PI * 2;
					return { x: centre.x + Math.cos(angle) * radius, y: centre.y + Math.sin(angle) * radius };
				});
			})
		);
		if (hull.length < 3) continue;
		for (const segment of segments) {
			if (memberSet.has(segment.source) || memberSet.has(segment.target)) continue;
			if (entersConvexHull(segment.a, segment.b, hull)) count += 1;
		}
	}
	return count;
}

/** Builds the convex hull of sampled dot circles; one/two members become a circle/capsule. */
function convexHull(points: Point[]): Point[] {
	const sorted = [...points].sort((a, b) => a.x - b.x || a.y - b.y);
	if (sorted.length < 3) return sorted;
	const half = (values: Point[]) => {
		const result: Point[] = [];
		for (const point of values) {
			while (
				result.length >= 2 &&
				orient(result[result.length - 2], result[result.length - 1], point) <= 0
			)
				result.pop();
			result.push(point);
		}
		return result;
	};
	return [...half(sorted).slice(0, -1), ...half(sorted.reverse()).slice(0, -1)];
}

/** Convex half-plane clipping; a positive interior interval excludes mere tangency. */
function entersConvexHull(start: Point, end: Point, hull: readonly Point[]): boolean {
	let low = 0;
	let high = 1;
	for (let index = 0; index < hull.length; index += 1) {
		const a = hull[index];
		const b = hull[(index + 1) % hull.length];
		const atStart = orient(a, b, start);
		const atEnd = orient(a, b, end);
		if (atStart < -epsilon && atEnd < -epsilon) return false;
		if (atStart >= -epsilon && atEnd >= -epsilon) continue;
		const t = atStart / (atStart - atEnd);
		if (atStart < -epsilon) low = Math.max(low, t);
		else high = Math.min(high, t);
		if (high - low <= epsilon) return false;
	}
	return high - low > epsilon;
}

/** The dots' bounding box, radii included. */
function boxOf(positions: ReadonlyMap<string, Point>, radii?: ReadonlyMap<string, number>) {
	let minX = Infinity,
		minY = Infinity,
		maxX = -Infinity,
		maxY = -Infinity;
	for (const [id, p] of positions) {
		const r = radii?.get(id) ?? 0;
		minX = Math.min(minX, p.x - r);
		minY = Math.min(minY, p.y - r);
		maxX = Math.max(maxX, p.x + r);
		maxY = Math.max(maxY, p.y + r);
	}
	return Number.isFinite(minX)
		? { width: maxX - minX, height: maxY - minY }
		: { width: 0, height: 0 };
}
