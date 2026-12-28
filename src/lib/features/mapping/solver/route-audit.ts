import type { LayoutScene, PositionedNode, RoutedEdge, Vec2 } from './types.ts';

export const tieWidth = { ordinary: 0.9, focus: 1.6, trace: 2 };
export const trunkWidth = (count: number) =>
	count > 1 ? 1.45 + 0.5 * Math.log2(count) : tieWidth.ordinary;

export function freeOverview(scene: LayoutScene, zoom: number) {
	if (scene.config?.grouping_keys?.length !== 0) return 0;
	const t = Math.max(0, Math.min(1, (zoom - 0.38) / 0.52));
	return 1 - t * t * (3 - 2 * t);
}

// Use the same area per worker as semantic zoom. Keep a common degree
// scale across the map, then respect each worker's local clearance.
// Filters leave positions unchanged, so they also leave the scale unchanged.
export function dotScale(scene: LayoutScene, zoom: number) {
	const overview = freeOverview(scene, zoom);
	if (!overview) return 1;
	const [left, top, right, bottom] = scene.bounds;
	const spacing =
		zoom * Math.sqrt(((right - left) * (bottom - top)) / Math.max(1, scene.nodes.length));
	const t = Math.max(0, Math.min(1, (spacing - 20) / 32));
	// Give sparse worksites more presence, including small maps that
	// already fit near detail zoom. The local budgets still cap each dot.
	const sparse = Math.max(0, Math.min(1, (spacing - 36) / 40));
	return 1 + overview * (-0.22 + 0.58 * t * t * (3 - 2 * t) + 0.22 * sparse);
}

export const ordinaryWidth = (overview: number) => tieWidth.ordinary - 0.15 * overview;

// Mirrors WorkerMark::radius before applying the display scale. These values are CSS pixels at every device
// scale. A worker's share of a crowded gap is fixed during the solve.
export function screenRadius(node: PositionedNode, zoom: number, scale: number) {
	const factor = zoom <= 1 ? zoom : Math.min(1.25, 1 + (zoom - 1) * 0.22);
	if (!node.mark) return node.radius * factor;
	const { base, minimum, space, tie } = node.mark;
	const room = Math.max(
		space * zoom - 0.6,
		space * zoom * 0.72,
		Math.min(space * zoom * 0.92, 1.6)
	);
	const line = Math.max(tie * zoom - 0.6, minimum * 0.82);
	const radius = Math.min(Math.max(base * factor, minimum), room, line);
	if (scale <= 1) return Math.min(radius, Math.max(1.6, radius * scale));
	// Never spend the knockout allowance on enlargement near a passing tie.
	return Math.max(radius, Math.min(radius * scale, room, tie * zoom - 0.6));
}

export function flatten(edge: RoutedEdge): Vec2[] {
	if (edge.points.length !== 3 || edge.is_spline) return edge.points;
	const [a, b, c] = edge.points as [Vec2, Vec2, Vec2];
	return Array.from({ length: 25 }, (_, i) => {
		const t = i / 24,
			s = 1 - t;
		return [
			s * s * a[0] + 2 * t * s * b[0] + t * t * c[0],
			s * s * a[1] + 2 * t * s * b[1] + t * t * c[1]
		];
	});
}

// Build once per immutable scene. One spatial query serves every zoom.
// Nested numeric maps keep distant and negative coordinates unambiguous.
export function prepareAudit(scene: LayoutScene) {
	const { nodes } = scene;
	const byId = new Map(nodes.map((n, i) => [n.id, i]));
	const cells = new Map<number, Map<number, number[]>>();
	const cell = (x: number) => Math.floor(x / 48);
	nodes.forEach(({ x, y }, i) => {
		const k = cell(x),
			j = cell(y);
		let col = cells.get(k);
		if (!col) cells.set(k, (col = new Map()));
		const ids = col.get(j);
		if (ids) ids.push(i);
		else col.set(j, [i]);
	});
	const paths = scene.edges.map(flatten);
	return (zooms: number[], hidden = new Set<string>(), _chart = true) => {
		void _chart;
		const visible = nodes.map((n) => !hidden.has(n.id));
		const bundled = new Map(
			scene.concourses.map((c) => [
				c.id,
				c.edge_indices.reduce((count, i) => {
					const e = scene.edges[i]!;
					return count + Number(!hidden.has(e.source) && !hidden.has(e.target));
				}, 0)
			])
		);
		const maxHalf = Math.max(0.75, 0.725 + 0.25 * Math.log2(Math.max(1, scene.edges.length)));
		let pad = 0;
		const scales = zooms.map((z) => {
			const overview = freeOverview(scene, z);
			const scale = dotScale(scene, z);
			const radii = nodes.map((n) => {
				const radius = screenRadius(n, z, scale);
				pad = Math.max(pad, (radius + 2 + maxHalf) / z);
				return radius;
			});
			return {
				z,
				radii,
				ordinaryHalf: ordinaryWidth(overview) / 2,
				hits: new Map<string, number>(),
				gaps: new Map<number, number>(),
				detours: [] as Vec2[][],
				stretches: [] as number[],
				intersections: 0,
				near: 0,
				bends: 0,
				length: 0,
				prevAngle: 0,
				turn: 0,
				dx: 0,
				dy: 0,
				len: 0,
				half: 0
			};
		});
		for (let index = 0; index < scene.edges.length; index++) {
			const e = scene.edges[index]!,
				pts = paths[index]!;
			if (pts.length < 2 || hidden.has(e.source) || hidden.has(e.target)) continue;
			const src = byId.get(e.source),
				dst = byId.get(e.target);
			const count = e.channel_id ? bundled.get(e.channel_id) : 0;
			for (const s of scales) {
				s.length = s.turn = s.prevAngle = 0;
				s.gaps.clear();
			}
			for (let i = 1; i < pts.length; i++) {
				const a = pts[i - 1]!,
					b = pts[i]!;
				const dx = b[0] - a[0],
					dy = b[1] - a[1];
				for (const s of scales) {
					s.dx = dx * s.z;
					s.dy = dy * s.z;
					s.len = Math.hypot(s.dx, s.dy);
					if (s.len < 1e-6) continue;
					if (e.is_spline) {
						const angle = Math.atan2(s.dy, s.dx);
						if (s.length) {
							s.turn += Math.atan2(Math.sin(angle - s.prevAngle), Math.cos(angle - s.prevAngle));
							if (Math.abs(s.turn) > 0.68) {
								s.bends++;
								s.turn = 0;
							}
						}
						s.prevAngle = angle;
					}
					s.length += s.len;
					s.half =
						count && s.z < 1.35 && i > 5 && i < pts.length - 5
							? trunkWidth(count) / 2
							: s.ordinaryHalf;
				}
				const left = Math.min(a[0], b[0]) - pad,
					right = Math.max(a[0], b[0]) + pad;
				const top = Math.min(a[1], b[1]) - pad,
					bottom = Math.max(a[1], b[1]) + pad;
				for (let k = cell(left); k <= cell(right); k++) {
					const col = cells.get(k);
					if (!col) continue;
					for (let j = cell(top); j <= cell(bottom); j++) {
						const ids = col.get(j);
						if (!ids) continue;
						for (const id of ids) {
							if (id === src || id === dst || !visible[id]) continue;
							const n = nodes[id]!;
							if (n.x < left || n.x > right || n.y < top || n.y > bottom) continue;
							// Keep screen-space arithmetic identical at threshold boundaries.
							for (const s of scales) {
								if (s.len < 1e-6) continue;
								const vx = n.x * s.z - a[0] * s.z,
									vy = n.y * s.z - a[1] * s.z;
								const t = Math.max(0, Math.min(1, (vx * s.dx + vy * s.dy) / (s.len * s.len)));
								const gap =
									Math.sqrt((vx - s.dx * t) ** 2 + (vy - s.dy * t) ** 2) - s.radii[id]! - s.half;
								if (gap < 2 && gap < (s.gaps.get(id) ?? Infinity)) s.gaps.set(id, gap);
							}
						}
					}
				}
			}
			const a = pts[0]!,
				b = pts.at(-1)!;
			const chord = Math.hypot(b[0] - a[0], b[1] - a[1]);
			for (const s of scales) {
				for (const [i, gap] of s.gaps) {
					const id = nodes[i]!.id;
					if (gap <= 0) s.intersections++;
					else s.near++;
					s.hits.set(id, Math.min(s.hits.get(id) ?? Infinity, gap));
				}
				const stretch = s.length / Math.max(0.001, s.z * chord);
				s.stretches.push(stretch);
				if (stretch > 1.25) s.detours.push(pts);
			}
		}
		return scales.map(({ hits, detours, intersections, near, stretches, bends }) => {
			const affected = [...hits.values()].filter((g) => g <= 0).length;
			stretches.sort((a, b) => a - b);
			return {
				hits,
				detours,
				metrics: {
					intersections,
					near,
					affected,
					detours: detours.length,
					p95: stretches[Math.ceil(0.95 * stretches.length) - 1] ?? 0,
					max: stretches.at(-1) ?? 0,
					bends: bends / Math.max(1, stretches.length)
				}
			};
		});
	};
}
