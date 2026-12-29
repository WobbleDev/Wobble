export type Assessment =
	'leader' | 'activist' | 'supporter' | 'disengaged' | 'hostile' | 'unassessed';

export interface AttributeDef {
	key: string;
	label: string;
	values: string[];
}

export interface PersonNode {
	id: string;
	name: string;
	assessment: Assessment;
	languages: string[];
	attributes: Record<string, string | null>;
}

export interface TieEdge {
	source: string;
	target: string;
	weight: number;
	kind: string;
}

export interface NetworkGraph {
	id: string;
	label: string;
	description: string;
	attribute_defs: AttributeDef[];
	default_grouping: string[];
	nodes: PersonNode[];
	edges: TieEdge[];
}

export interface LayoutConfig {
	composition?: number;
	grouping_keys: string[];
	free_aspect?: number;
	bridge_gravity: number;
	lane_spacing: number;
	seed: number;
	separate_dots?: boolean;
}

export type Vec2 = [number, number];
export type LabelAlign = 'left' | 'center' | 'right';

export interface WorkerMark {
	base: number;
	minimum: number;
	space: number;
	tie: number;
}

export interface PositionedNode {
	id: string;
	name: string;
	assessment: Assessment;
	languages: string[];
	attributes: Record<string, string | null>;
	x: number;
	y: number;
	radius: number;
	mark: WorkerMark;
	degree: number;
	capped_degree: number;
	weighted_degree: number;
	betweenness: number;
	pull_score: number;
	cross_group_degree: number;
	cross_hull_ratio: number;
	is_bridge: boolean;
	is_pier_docked: boolean;
	community_id: number;
	region_id?: number;
	is_isolated_component: boolean;
	organizer_hops: number | null;
	group_path: Array<string | null>;
	hull_id: string | null;
	sub_hull_id: string | null;
}

export interface HullContour {
	id: string;
	label: string;
	depth: number;
	parent_id: string | null;
	attribute_key: string;
	attribute_value: string;
	is_community: boolean;
	is_isolate_shelf: boolean;
	member_count: number;
	member_ids: string[];
	/** [Leader, Activist, Supporter, Disengaged, Hostile, Unassessed] */
	assessment_counts: [number, number, number, number, number, number];
	polygon: Vec2[];
	centroid: Vec2;
	label_anchor: Vec2;
	label_align: LabelAlign;
	area: number;
}

export interface GuideRing {
	radius: number;
	label: string;
	is_dashed: boolean;
}

export interface RoutedEdge {
	index: number;
	source: string;
	target: string;
	weight: number;
	kind: string;
	is_cross_group: boolean;
	is_cross_subgroup: boolean;
	is_spine: boolean;
	overview_alpha: number;
	channel_id: string | null;
	lane_index: number;
	lane_count: number;
	is_spline: boolean;
	direct_control?: Vec2;
	points: Vec2[];
}

export interface PlacedLabel {
	node_id: string;
	text: string;
	x: number;
	y: number;
	width: number;
	height: number;
	align: LabelAlign;
	priority: number;
	z_appear: number;
	is_hub: boolean;
	is_bridge: boolean;
	leader_to?: Vec2;
}

export interface Telemetry {
	dataset: string;
	solve_ms: number;
	node_count: number;
	edge_count: number;
	cross_group_edges: number;
	hull_count: number;
	node_overlaps: number;
	label_overlaps: number;
	edge_crossings: number;
	intra_crossings: number;
	inter_crossings: number;
	min_crossing_angle_deg: number;
	fit_zoom: number;
	members_outside_hull: number;
	foreign_in_hull: number;
	l2_sibling_overlap: number;
	p50_spacing_ratio: number;
	label_ov_fit: number;
	top_hubs_labeled: number;
	top_hubs_total: number;
	reached_count: number;
	stage_ms: [number, number, number, number];
}

export interface WorksiteProfile {
	scale_regime: 'micro' | 'atelier' | 'campus' | 'metropolis' | string;
	skew_ratio: number;
	bridge_ratio: number;
	isolate_ratio: number;
	unassessed_ratio: number;
	avg_degree: number;
	adaptations: string[];
}

export interface ConcourseBridge {
	id: string;
	hull_a: string;
	hull_b: string;
	bridge_count: number;
	edge_indices: number[];
	portal_a: Vec2;
	portal_b: Vec2;
	spine: Vec2[];
	badge_pos: Vec2;
}

export interface LayoutScene {
	dataset: string;
	config: LayoutConfig;
	bounds: [number, number, number, number];
	nodes: PositionedNode[];
	hulls: HullContour[];
	guide_rings: GuideRing[];
	edges: RoutedEdge[];
	concourses: ConcourseBridge[];
	labels: PlacedLabel[];
	profile: WorksiteProfile;
	telemetry: Telemetry;
}

export interface CameraState {
	x: number;
	y: number;
	zoom: number;
}
