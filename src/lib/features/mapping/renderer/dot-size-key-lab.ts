import { dotScale, screenRadius } from '../solver/route-audit.ts';
import type { LayoutScene, PositionedNode, WorkerMark } from '../solver/types.ts';

/** The gap between one step's circle and the next, past its label. */
const STEP_GAP = 20;

const KEY_COUNTS = [0, 1, 2, 3, 4, 5] as const;

/** Mirrors `degree_radius` in `crates/wobble-map-engine/src/model.rs`. */
const DEGREE_BASE = [3.5, 4.9, 6.5, 8.3, 10.3, 12.4] as const;

/** Mirrors `WorkerMark::new` minimum radii in `crates/wobble-map-engine/src/model.rs`. */
const DEGREE_MINIMUM = [2.25, 2.75, 3.25, 3.75, 4.25, 5.0] as const;

export type DotKeyStep = { count: number; r: number; label: string; x: number };

/**
 * Uncrowded `WorkerMark` matching `crates/wobble-map-engine/src/model.rs` `WorkerMark::new(degree)`
 * with effectively unbounded `space` and `tie` so legend dots show the reference radii for a
 * degree without local congestion clamping.
 */
function workerMarkFor(degree: number): WorkerMark {
	const index = Math.min(Math.max(0, Math.floor(degree)), 5);
	return {
		base: DEGREE_BASE[index]!,
		minimum: DEGREE_MINIMUM[index]!,
		space: 1e6,
		tie: 1e6
	};
}

function syntheticNode(degree: number): PositionedNode {
	const mark = workerMarkFor(degree);
	return {
		id: `dot-key-${degree}`,
		name: '',
		assessment: 'unassessed',
		languages: [],
		attributes: {},
		x: 0,
		y: 0,
		radius: mark.base,
		mark,
		degree,
		capped_degree: Math.min(Math.max(0, Math.floor(degree)), 5),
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

/**
 * Dot-size key geometry matching the live lab renderer's `screenRadius` and `dotScale` values.
 * Before the first solve (when `scene` or `zoom` is absent), falls back to `zoom = 1` and
 * `scale = 1`, producing the uncrowded `WorkerMark::new(degree)` base radii (`3.5..12.4` CSS px).
 */
export function labDotSizeKeyGeometry(
	scene?: LayoutScene,
	zoom?: number
): {
	steps: DotKeyStep[];
	width: number;
	height: number;
} {
	const hasSceneAndZoom = scene !== undefined && zoom !== undefined;
	const effectiveZoom = hasSceneAndZoom ? zoom : 1;
	const scale = hasSceneAndZoom ? dotScale(scene, zoom) : 1;
	let x = 0;
	const steps = KEY_COUNTS.map((count) => {
		const r = screenRadius(syntheticNode(count), effectiveZoom, scale);
		const step: DotKeyStep = {
			count,
			r,
			label: count === 5 ? '5+' : String(count),
			x: x + r
		};
		x += 2 * r + STEP_GAP;
		return step;
	});
	const last = steps.at(-1)!;
	return {
		steps,
		width: Math.ceil(last.x + last.r + 22),
		height: Math.max(24, Math.ceil(2 * last.r) + 2)
	};
}
