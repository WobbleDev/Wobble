import type { LayoutConfig, LayoutScene, NetworkGraph, PositionedNode, Vec2 } from './types.ts';
import { prepareAudit } from './route-audit.ts';

export const plans = ['Original', 'Neighborhoods', 'Floor plan'] as const;
const distance = (a: PositionedNode, b: PositionedNode) => Math.hypot(a.x - b.x, a.y - b.y);

// Identity and membership are contracts, not score contributions.
export function violations(s: LayoutScene, original: LayoutScene) {
	const issues: string[] = [];
	const t = s.telemetry;
	const byId = new Map(s.nodes.map((n) => [n.id, n]));
	if (
		t.node_overlaps ||
		t.members_outside_hull ||
		t.foreign_in_hull ||
		t.l2_sibling_overlap > 0.001
	)
		issues.push('Worker or room overlap');
	if (
		s.nodes.length !== original.nodes.length ||
		byId.size !== s.nodes.length ||
		original.nodes.some((n) => {
			const v = byId.get(n.id);
			return (
				!v ||
				v.hull_id !== n.hull_id ||
				v.sub_hull_id !== n.sub_hull_id ||
				v.assessment !== n.assessment ||
				!Number.isFinite(v.x + v.y + v.radius)
			);
		})
	)
		issues.push('Worker identity or membership');
	const matches = (pt: Vec2 | undefined, n: PositionedNode | undefined) =>
		pt && n && Math.hypot(pt[0] - n.x, pt[1] - n.y) <= n.radius + 0.01;
	if (
		s.edges.length !== original.edges.length ||
		s.edges.some((e, i) => {
			const other = original.edges[i]!;
			return (
				e.source !== other.source ||
				e.target !== other.target ||
				!matches(e.points[0], byId.get(e.source)) ||
				!matches(e.points.at(-1), byId.get(e.target)) ||
				e.points.some((p) => !Number.isFinite(p[0] + p[1]))
			);
		})
	)
		issues.push('Relationship endpoints');
	const seen = new Set<number>();
	for (const c of s.concourses) {
		if (
			c.bridge_count !== c.edge_indices.length ||
			c.edge_indices.some((i) => {
				if (seen.has(i)) return true;
				seen.add(i);
				return s.edges[i]?.channel_id !== c.id;
			})
		) {
			issues.push('Bundle accounting');
			break;
		}
	}
	if (s.concourses.length && seen.size !== t.cross_group_edges) issues.push('Missing bundled tie');
	return issues;
}

export function measure(s: LayoutScene, original: LayoutScene) {
	const [x, y, r, b] = s.bounds;
	const width = Math.max(1, r - x),
		height = Math.max(1, b - y);
	const byId = new Map(s.nodes.map((n) => [n.id, n]));
	const rooms = s.hulls.filter((h) => !h.depth && !h.is_isolate_shelf);
	const area = rooms.reduce((a, h) => a + h.area, 0) || 1;
	const count = Math.max(1, s.nodes.length);
	const balance =
		rooms.reduce((a, h) => a + Math.abs(h.area / area - h.member_count / count), 0) / 2;
	const movement =
		original.nodes.reduce((a, n) => a + distance(n, byId.get(n.id) ?? n), 0) /
		count /
		Math.hypot(width, height);
	let alignment = 0,
		localLength = 0,
		externalLength = 0,
		internal = 0;
	for (const e of s.edges) {
		const a = byId.get(e.source),
			b = byId.get(e.target);
		if (!a || !b) continue;
		const len = distance(a, b);
		if (e.is_cross_group) externalLength += len;
		else {
			internal++;
			localLength += len;
			alignment += Math.abs(Math.sin(4 * Math.atan2(a.y - b.y, a.x - b.x)));
		}
	}
	const scale = Math.sqrt((width * height) / count);
	return {
		balance,
		movement,
		alignment: alignment / Math.max(1, internal),
		localLength: localLength / Math.max(1, internal) / scale,
		externalLength:
			externalLength / Math.max(1, s.telemetry.cross_group_edges) / Math.hypot(width, height),
		coverage: s.telemetry.top_hubs_labeled / Math.max(1, s.telemetry.top_hubs_total),
		labelConflicts: s.telemetry.label_ov_fit,
		issues: violations(s, original)
	};
}

export function auditScales(scene: LayoutScene) {
	const [x, y, r, b] = scene.bounds;
	const fit = Math.min(854.4 / (r - x), 440 / (b - y), 1.75);
	return prepareAudit(scene)([fit, 1, 2]).map((a) => a.metrics);
}

function assess(
	scene: LayoutScene,
	original: LayoutScene,
	index: number,
	scales: ReturnType<typeof auditScales>
) {
	const base = measure(scene, original);
	const contacts = scales.map((m) => m.intersections);
	const near = scales.reduce((a, v) => a + v.near, 0);
	const n = Math.max(1, scene.nodes.length);
	const stretch = scales[0]!.p95;
	const quality =
		100 -
		(contacts.reduce((a, c) => a + c, 0) * 18 + near * 2 + base.labelConflicts * 4) / n -
		12 * (stretch - 1) -
		8 * base.balance -
		8 * base.alignment -
		6 * base.localLength -
		5 * base.externalLength -
		4 * base.movement +
		6 * base.coverage;
	return {
		...base,
		scales,
		contacts,
		near,
		stretch,
		quality,
		index,
		name:
			scene.config.grouping_keys.length === 0
				? ['Balanced', 'Closer ties', 'More space'][index]!
				: plans[index]!,
		decision: '',
		eligible: false,
		bonus: 0
	};
}
export type Evaluation = ReturnType<typeof assess>;
export interface Candidate {
	scene: LayoutScene;
	report: Evaluation;
}

function guard(c: Evaluation, b: Evaluation) {
	if (c.issues.length) return c.issues.join(', ');
	if (b.issues.length) return '';
	if (c.contacts.some((v, i) => v > b.contacts[i]!)) return 'More worker contacts';
	if (c.near > b.near + Math.max(2, b.near * 0.06)) return 'More near misses';
	if (c.stretch > b.stretch + 0.04 || c.scales[0]!.max > b.scales[0]!.max + 0.15)
		return 'Longer detours';
	if (c.labelConflicts > b.labelConflicts || c.coverage + 0.1 < b.coverage)
		return 'Weaker label coverage';
	if (c.balance > b.balance + 0.05) return 'Less proportional area';
	return '';
}

// The budget is a number of solves, independent of machine speed. Never
// change the winning geometry in response to the camera or active lens.
export function variants(count: number, free: boolean) {
	return free && count > 140 ? [0] : count > 600 ? [0, 2] : [0, 1, 2];
}

export type Plan = { index: number; scene: LayoutScene; scales: ReturnType<typeof auditScales> };

export function comparePlans(plans: Plan[]) {
	const original = plans[0]!.scene;
	const candidates: Candidate[] = [];
	for (const { index, scene, scales } of plans) {
		const report = assess(scene, original, index, scales);
		const reason = guard(report, candidates.find((c) => c.report.eligible)?.report ?? report);
		report.eligible = !reason;
		report.decision = reason;
		candidates.push({ scene, report });
	}
	return candidates;
}

export function compose(solve: (variant: number, separateDots: boolean) => LayoutScene) {
	const solveAll = (separateDots: boolean) => {
		const original = solve(0, separateDots);
		return variants(original.nodes.length, original.config.grouping_keys.length === 0).map(
			(index) => ({ index, scene: index === 0 ? original : solve(index, separateDots) })
		);
	};
	const evaluate = (solved: ReturnType<typeof solveAll>) =>
		comparePlans(solved.map((plan) => ({ ...plan, scales: auditScales(plan.scene) })));

	// A crowded Worksite can leave dots covering each other in every plan. Only then solve again
	// with them moved apart, so a map that already works keeps its shape.
	const solved = solveAll(false);
	const covered = (plan: (typeof solved)[number]) => plan.scene.telemetry.node_overlaps > 0;
	// Plans that are all covered cannot be chosen, so their routes are not worth auditing.
	let candidates = solved.every(covered) ? undefined : evaluate(solved);
	if (!candidates || (!candidates.some((c) => c.report.eligible) && solved.some(covered)))
		candidates = evaluate(solveAll(true));
	return rank(candidates);
}

export function rank(input: Candidate[]) {
	const candidates = input.map((c) => ({ ...c, report: { ...c.report, bonus: 0 } }));
	const eligible = candidates.filter((c) => c.report.eligible);
	if (!eligible.length) throw new Error('No valid composition: ' + candidates[0]!.report.decision);
	const winner = eligible.reduce((a, b) => (b.report.quality > a.report.quality + 0.00001 ? b : a));
	for (const c of eligible) c.report.decision = c === winner ? 'Selected' : 'Lower score';
	return { winner, candidates };
}

export function solveGraphPlans(
	graph: NetworkGraph,
	config: LayoutConfig,
	solveJson: (graphJson: string, configJson: string) => string
) {
	const graphJson = JSON.stringify(graph);
	return compose((composition, separate_dots) => {
		const scene = JSON.parse(
			solveJson(graphJson, JSON.stringify({ ...config, composition, separate_dots }))
		) as LayoutScene & { error?: string };
		if (scene.error) throw new Error(scene.error);
		return scene;
	});
}
