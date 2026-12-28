// @module-tag mapping
import { describe, expect, it } from 'vitest';
import { dotSizeKeyGeometry } from './dot-size-key.ts';
import { dotScale, screenRadius } from './solver/route-audit.ts';
import type { LayoutScene, PositionedNode } from './solver/types.ts';

const WORKER_MARK_BASE = [3.5, 4.9, 6.5, 8.3, 10.3, 12.4] as const;
const WORKER_MARK_MIN = [2.25, 2.75, 3.25, 3.75, 4.25, 5.0] as const;

function makeNode(id: string, degree: number): PositionedNode {
	const index = Math.min(degree, 5);
	return {
		id,
		name: id,
		assessment: 'supporter',
		languages: [],
		attributes: {},
		x: 0,
		y: 0,
		radius: WORKER_MARK_BASE[index]!,
		mark: {
			base: WORKER_MARK_BASE[index]!,
			minimum: WORKER_MARK_MIN[index]!,
			space: 1e6,
			tie: 1e6
		},
		degree,
		capped_degree: index,
		weighted_degree: degree,
		betweenness: 0,
		pull_score: 0,
		cross_group_degree: 0,
		cross_hull_ratio: 0,
		is_bridge: false,
		is_pier_docked: false,
		community_id: 0,
		is_isolated_component: degree === 0,
		organizer_hops: null,
		group_path: [],
		hull_id: null,
		sub_hull_id: null
	};
}

function makeScene(options: {
	groupingKeys: string[];
	bounds: [number, number, number, number];
	nodeCount: number;
}): LayoutScene {
	const nodes = Array.from({ length: options.nodeCount }, (_, index) =>
		makeNode(`w-${index}`, index % 6)
	);
	return {
		dataset: 'test',
		config: {
			grouping_keys: options.groupingKeys,
			bridge_gravity: 0.9,
			lane_spacing: 7.2,
			seed: 42
		},
		bounds: options.bounds,
		nodes,
		hulls: [],
		guide_rings: [],
		edges: [],
		concourses: [],
		labels: [],
		profile: {
			scale_regime: 'atelier',
			skew_ratio: 1,
			bridge_ratio: 0,
			isolate_ratio: 0,
			unassessed_ratio: 0,
			avg_degree: 2,
			adaptations: []
		},
		telemetry: {
			dataset: 'test',
			solve_ms: 1,
			node_count: options.nodeCount,
			edge_count: 0,
			cross_group_edges: 0,
			hull_count: 0,
			node_overlaps: 0,
			label_overlaps: 0,
			edge_crossings: 0,
			intra_crossings: 0,
			inter_crossings: 0,
			min_crossing_angle_deg: 0,
			fit_zoom: 1,
			members_outside_hull: 0,
			foreign_in_hull: 0,
			l2_sibling_overlap: 0,
			p50_spacing_ratio: 1,
			label_ov_fit: 0,
			top_hubs_labeled: 0,
			top_hubs_total: 0,
			reached_count: 0,
			stage_ms: [0, 0, 0, 0]
		}
	};
}

describe('dotSizeKeyGeometry', () => {
	it('returns steps 0 through 5+ with WorkerMark base radii when scene is undefined', () => {
		const { steps, width, height } = dotSizeKeyGeometry();
		expect(steps.map((step) => step.label)).toEqual(['0', '1', '2', '3', '4', '5+']);
		expect(steps.map((step) => step.count)).toEqual([0, 1, 2, 3, 4, 5]);
		expect(steps.map((step) => step.r)).toEqual([...WORKER_MARK_BASE]);
		const last = steps.at(-1)!;
		expect(width).toBe(Math.ceil(last.x + last.r + 22));
		expect(height).toBe(Math.max(24, Math.ceil(2 * last.r) + 2));
	});

	it('falls back to zoom 1 and scale 1 when zoom is omitted', () => {
		const scene = makeScene({ groupingKeys: [], bounds: [0, 0, 400, 400], nodeCount: 16 });
		expect(dotSizeKeyGeometry(scene)).toEqual(dotSizeKeyGeometry());
	});

	it('matches screenRadius at dotScale for dense and sparse Free overview scenes', () => {
		const denseFree = makeScene({
			groupingKeys: [],
			bounds: [0, 0, 200, 200],
			nodeCount: 100
		});
		const denseZoom = 0.35;
		const denseScale = dotScale(denseFree, denseZoom);
		expect(denseScale).toBeLessThan(1);
		for (const step of dotSizeKeyGeometry(denseFree, denseZoom).steps) {
			expect(step.r).toBeCloseTo(
				screenRadius(makeNode(`dense-${step.count}`, step.count), denseZoom, denseScale)
			);
		}

		const sparseFree = makeScene({
			groupingKeys: [],
			bounds: [0, 0, 2000, 2000],
			nodeCount: 25
		});
		const sparseZoom = 0.35;
		const sparseScale = dotScale(sparseFree, sparseZoom);
		expect(sparseScale).toBeGreaterThan(1);
		for (const step of dotSizeKeyGeometry(sparseFree, sparseZoom).steps) {
			expect(step.r).toBeCloseTo(
				screenRadius(makeNode(`sparse-${step.count}`, step.count), sparseZoom, sparseScale)
			);
		}
	});

	it('matches screenRadius at scale 1 for Grouped scenes', () => {
		const grouped = makeScene({
			groupingKeys: ['department'],
			bounds: [0, 0, 800, 600],
			nodeCount: 80
		});
		for (const zoom of [0.35, 1, 1.8]) {
			expect(dotScale(grouped, zoom)).toBe(1);
			for (const step of dotSizeKeyGeometry(grouped, zoom).steps) {
				expect(step.r).toBeCloseTo(
					screenRadius(makeNode(`grouped-${step.count}`, step.count), zoom, 1)
				);
			}
		}
	});

	it('keeps monotonic radii and non-overlapping 20px gaps between consecutive circles', () => {
		const scenes: Array<[LayoutScene | undefined, number | undefined]> = [
			[undefined, undefined],
			[makeScene({ groupingKeys: [], bounds: [0, 0, 200, 200], nodeCount: 100 }), 0.35],
			[makeScene({ groupingKeys: [], bounds: [0, 0, 2000, 2000], nodeCount: 25 }), 0.5],
			[makeScene({ groupingKeys: ['department'], bounds: [0, 0, 800, 600], nodeCount: 80 }), 1.5]
		];
		for (const [scene, zoom] of scenes) {
			const { steps, width, height } = dotSizeKeyGeometry(scene, zoom);
			for (let index = 1; index < steps.length; index += 1) {
				expect(steps[index]!.r).toBeGreaterThanOrEqual(steps[index - 1]!.r);
				expect(steps[index]!.x - steps[index]!.r).toBeCloseTo(
					steps[index - 1]!.x + steps[index - 1]!.r + 20
				);
			}
			const last = steps.at(-1)!;
			expect(width).toBeGreaterThanOrEqual(last.x + last.r);
			expect(height).toBeGreaterThanOrEqual(2 * last.r);
		}
	});
});
