/**
 * Pure adapter translating Wobble's live Worker graph and active grouping projection
 * into the solver's `NetworkGraph` contract. Keeps stable worker IDs, preserves every
 * unique undirected relationship (no degree cap), and encodes region keys safely so
 * missing answers, parent regions, and child regions never collide.
 */
import type { WorkerGraphLink, WorkerGraphNode } from '../engine/graph.ts';
import type { Assessment, AttributeDef, NetworkGraph, PersonNode, TieEdge } from './types.ts';

const ASSESSMENT_MAP: Record<WorkerGraphNode['assessment'], Assessment> = {
	Leader: 'leader',
	Activist: 'activist',
	Supporter: 'supporter',
	Disengaged: 'disengaged',
	Hostile: 'hostile',
	Unassessed: 'unassessed'
};

export interface SolverGroupingRegion {
	key: string;
	label: string;
}

export interface SolverGroupingSpec {
	primaryKey: string;
	primaryLabel: string;
	primaryRegions: readonly SolverGroupingRegion[];
	secondaryKey?: string;
	secondaryLabel?: string;
	secondaryRegions?: readonly SolverGroupingRegion[];
	regionOf: ReadonlyMap<string, { group: string; subGroup?: string }>;
}

export interface BuiltSolverGraph {
	graph: NetworkGraph;
	groupingKeys: string[];
	primaryLabels: ReadonlyMap<string, string>;
	secondaryLabels: ReadonlyMap<string, string>;
	graphRevision: string;
}

function compareStrings(a: string, b: string): number {
	return a < b ? -1 : a > b ? 1 : 0;
}

/**
 * Encodes a Wobble region key into a slash-free, non-empty, injective solver attribute value.
 * `''` (the missing-answer region) maps to `'missing'`; all other keys carry an `'r_'` prefix
 * so literal `'missing'` and keys containing slashes never collide.
 */
export function encodeRegionKey(key: string): string {
	if (key === '') return 'missing';
	return `r_${encodeURIComponent(key)}`;
}

/**
 * Decodes a solver attribute value produced by `encodeRegionKey` back to a Wobble region key.
 * `'missing'` maps to `''` (`NO_VALUE_REGION`); `'r_'`-prefixed values are URI-decoded.
 */
export function decodeRegionKey(encoded: string): string {
	if (encoded === 'missing') return '';
	if (encoded.startsWith('r_')) return decodeURIComponent(encoded.slice(2));
	return encoded;
}

/**
 * Formats a solver region (and optional sub-region) as Wobble's region label key,
 * mapping missing values to `'__unassigned'`.
 */
export function wobbleRegionLabelKey(encodedPrimary: string, encodedSecondary?: string): string {
	const toKey = (enc: string) => {
		const raw = decodeRegionKey(enc);
		return raw === '' ? '__unassigned' : raw;
	};
	return encodedSecondary !== undefined
		? `${toKey(encodedPrimary)}::${toKey(encodedSecondary)}`
		: toKey(encodedPrimary);
}

/** Maps Wobble's title-case assessment label to the solver's lowercase `Assessment`. */
export function toLabAssessment(assessment: WorkerGraphNode['assessment']): Assessment {
	return ASSESSMENT_MAP[assessment];
}

function buildAttributeDef(
	key: string,
	label: string,
	regions: readonly SolverGroupingRegion[]
): { def: AttributeDef; labels: Map<string, string> } {
	const values: string[] = [];
	const labels = new Map<string, string>();
	for (const region of regions) {
		const encoded = encodeRegionKey(region.key);
		values.push(encoded);
		labels.set(encoded, region.label);
	}
	return { def: { key, label, values }, labels };
}

function buildEdges(links: readonly WorkerGraphLink[], validIds: ReadonlySet<string>): TieEdge[] {
	const seen = new Set<string>();
	const edges: TieEdge[] = [];
	for (const link of links) {
		const a = link.source;
		const b = link.target;
		if (a === b || !validIds.has(a) || !validIds.has(b)) continue;
		const [source, target] = a < b ? [a, b] : [b, a];
		const pairKey = JSON.stringify([source, target]);
		if (seen.has(pairKey)) continue;
		seen.add(pairKey);
		edges.push({ source, target, weight: 1, kind: 'tie' });
	}
	edges.sort((left, right) => {
		const bySource = compareStrings(left.source, right.source);
		return bySource !== 0 ? bySource : compareStrings(left.target, right.target);
	});
	return edges;
}

/**
 * Builds the solver `NetworkGraph` without mutating input nodes or links.
 * Returns a deterministic `graphRevision` covering sorted nodes, canonical edges,
 * and `attribute_defs`.
 */
export function buildSolverGraph(input: {
	worksiteId: string;
	nodes: readonly WorkerGraphNode[];
	links: readonly WorkerGraphLink[];
	grouping?: SolverGroupingSpec;
}): BuiltSolverGraph {
	const { worksiteId, grouping } = input;
	const validIds = new Set(input.nodes.map((node) => node.id));
	const edges = buildEdges(input.links, validIds);

	const attributeDefs: AttributeDef[] = [];
	const groupingKeys: string[] = [];
	let primaryLabels = new Map<string, string>();
	let secondaryLabels = new Map<string, string>();

	if (grouping) {
		const primary = buildAttributeDef(
			grouping.primaryKey,
			grouping.primaryLabel,
			grouping.primaryRegions
		);
		attributeDefs.push(primary.def);
		groupingKeys.push(grouping.primaryKey);
		primaryLabels = primary.labels;

		if (grouping.secondaryKey !== undefined) {
			const secondary = buildAttributeDef(
				grouping.secondaryKey,
				grouping.secondaryLabel ?? grouping.secondaryKey,
				grouping.secondaryRegions ?? []
			);
			attributeDefs.push(secondary.def);
			groupingKeys.push(grouping.secondaryKey);
			secondaryLabels = secondary.labels;
		}
	}

	const nodes: PersonNode[] = input.nodes.map((node) => {
		const attributes: Record<string, string | null> = {};
		if (grouping) {
			const cell = grouping.regionOf.get(node.id);
			attributes[grouping.primaryKey] = encodeRegionKey(cell?.group ?? '');
			if (grouping.secondaryKey !== undefined) {
				attributes[grouping.secondaryKey] = encodeRegionKey(cell?.subGroup ?? '');
			}
		}
		return {
			id: node.id,
			name: node.name,
			assessment: toLabAssessment(node.assessment),
			languages: node.languages ? [...node.languages] : [],
			attributes
		};
	});

	const revisionNodes = nodes
		.map((node) => [
			node.id,
			node.name,
			node.assessment,
			groupingKeys.map((key) => node.attributes[key] ?? null)
		])
		.sort((left, right) => compareStrings(left[0] as string, right[0] as string));
	const revisionEdges = edges.map((edge) => [edge.source, edge.target]);
	const graphRevision = JSON.stringify({
		attribute_defs: attributeDefs,
		nodes: revisionNodes,
		edges: revisionEdges
	});

	return {
		graph: {
			id: worksiteId,
			label: worksiteId,
			description: '',
			attribute_defs: attributeDefs,
			default_grouping: [...groupingKeys],
			nodes,
			edges
		},
		groupingKeys,
		primaryLabels,
		secondaryLabels,
		graphRevision
	};
}
