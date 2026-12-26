/**
 * The single source for what the map shows: the effective layout, the visible nodes
 * and ties, which Workers carry labels, and which region each tie belongs to.
 */
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { groupValue, isolatedDegrees, linkEndId } from './layout/graph-analysis.ts';
import { smallNetworkLimit, type MapLayoutMode, type NoAnswerWords } from './engine/types.ts';
import type { WorkerGraphLink, WorkerGraphNode } from './engine/graph.ts';

/** The no-answer words in the page's language, for the layout, which looks none up itself. */
export const noAnswerWords: NoAnswerWords = {
	label: (attribute) => m.mapping_no_answer_attribute({ attribute }),
	description: 'No selection'
};

/** The derived view the canvas draws: what is visible, and what is emphasised. */
export type MapViewModel = {
	effectiveLayout: MapLayoutMode;
	/** Whether the Isolate focus is on: it needs a selected Worker, and moves no dot. */
	isolated: boolean;
	/** The Workers the arrangement places: everyone the filters leave, whatever the focus. */
	layoutNodes: readonly WorkerGraphNode[];
	layoutLinks: readonly WorkerGraphLink[];
	/** The Workers and ties the map draws: the layout set narrowed by the Isolate focus. */
	visibleNodes: readonly WorkerGraphNode[];
	visibleLinks: readonly WorkerGraphLink[];
	selectedId: string;
	hoveredId: string;
	ghostedIds: ReadonlySet<string>;
	labelIds: ReadonlySet<string>;
	/**
	 * The Workers whose names stand at rest, in priority order: the same cap and
	 * ranking as `labelIds` with selection and hover neutralized, so the
	 * composition can reserve them without ever depending on the pointer.
	 */
	restingLabelIds: ReadonlySet<string>;
	spotlightIds: ReadonlySet<string>;
	/**
	 * The Workers a complete Highlight query selects. Undefined when there is no
	 * complete query, so nothing is faded by it; an empty set fades everyone. Separate
	 * from `spotlightIds`, which is hover and search driven and transient.
	 */
	highlightIds: ReadonlySet<string> | undefined;
	/** Each drawn Relationship read as crossing between regions or staying within one. */
	linkRegions: ReadonlyMap<string, LinkRegion>;
};

/**
 * The one place the drawn layout mode is decided, so the rule cannot drift
 * between the state, the wrapper and the canvas.
 *
 * - Without a grouping there are no regions to group into, so any mode draws
 *   `free` (the ungrouped stress layout).
 * - Isolate is a focus, not a layout mode: it never changes the layout.
 */
export function resolveEffectiveLayout(
	layout: MapLayoutMode,
	groupingAttribute: WorkerAttributeDefinition | undefined
): MapLayoutMode {
	return groupingAttribute ? layout : 'free';
}

/**
 * The Isolate drawn-set rule, partitioned once: the selected Worker and its first
 * degree at full strength, its second degree ghosted, everyone else outside the
 * neighbourhood. Undefined when Isolate is not in effect.
 */
type IsolateNeighbourhood = {
	selectedId: string;
	/** The Workers one Relationship away, drawn at full strength. */
	firstDegree: ReadonlySet<string>;
	/** The Workers two away, drawn faded. */
	secondDegree: ReadonlySet<string>;
	/** The selected Worker and both degrees: everyone Isolate keeps on the map. */
	keptIds: ReadonlySet<string>;
};

export function isolateNeighbourhood(
	adjacency: Map<string, Set<string>>,
	selectedId: string,
	isolated: boolean
): IsolateNeighbourhood | undefined {
	if (!isIsolateInEffect(isolated, selectedId)) return undefined;
	const { firstDegree, secondDegree } = isolatedDegrees(adjacency, selectedId);
	return {
		selectedId,
		firstDegree: new Set(firstDegree),
		secondDegree: new Set(secondDegree),
		keptIds: new Set([selectedId, ...firstDegree, ...secondDegree])
	};
}

/**
 * The Relationships Isolate draws: those touching the selected Worker, those
 * between two first-degree Workers, and the ones between a first- and a
 * second-degree Worker (drawn ghosted, like the second degree itself).
 *
 * Two second-degree Workers are never joined on the map — that Relationship lies at the rim of
 * the neighbourhood rather than part of how it is reached, and drawing it
 * would turn it into a tangle — and neither is a Relationship touching anyone
 * outside the neighbourhood.
 */
export function isolateDrawnLinkIds(
	links: readonly WorkerGraphLink[],
	neighbourhood: IsolateNeighbourhood
): Set<string> {
	const { selectedId, firstDegree, secondDegree } = neighbourhood;
	const kept = (id: string) => id === selectedId || firstDegree.has(id) || secondDegree.has(id);
	const drawn = new Set<string>();

	for (const link of links) {
		const source = linkEndId(link.source);
		const target = linkEndId(link.target);
		if (!kept(source) || !kept(target)) continue;
		if (secondDegree.has(source) && secondDegree.has(target)) continue;
		drawn.add(link.id);
	}

	return drawn;
}

/** Isolate is in effect only while a Worker is selected to isolate. */
export function isIsolateInEffect(isolated: boolean, selectedId: string): boolean {
	return isolated && selectedId !== '';
}

/** How far Isolate's fit keeps the drawn set from the free canvas's edges. */
export const isolateFitPadding = 56;

type Camera = { zoom: number; panX: number; panY: number };
type Size = { width: number; height: number };

/**
 * How far the canvas has shrunk or grown since the arrangement was laid out: the
 * smaller of the two size ratios. It depends only on the two sizes, never on the
 * path between them, so any resize back to the layout size gives exactly 1.
 */
export function viewportFactor(layout: Size, live: Size): number {
	if (layout.width <= 0 || layout.height <= 0 || live.width <= 0 || live.height <= 0) return 1;
	return Math.min(live.width / layout.width, live.height / layout.height);
}

/**
 * The viewport refit: the camera shown for the live canvas, read from a reference
 * camera held in the layout canvas's frame. Zoom and pan scale about the canvas
 * centre (the map's origin), so a smaller window zooms the whole map out and a
 * larger one zooms it back in. A view-level reading: the arrangement is untouched.
 */
export function cameraForSize(input: { reference: Camera; layout: Size; live: Size }): Camera {
	const factor = viewportFactor(input.layout, input.live);
	const { reference } = input;
	return {
		zoom: reference.zoom * factor,
		panX: reference.panX * factor,
		panY: reference.panY * factor
	};
}

/** The reference camera a camera the organizer set at the live size stands for. */
export function referenceFromCamera(input: { camera: Camera; layout: Size; live: Size }): Camera {
	const factor = viewportFactor(input.layout, input.live);
	const { camera } = input;
	return { zoom: camera.zoom / factor, panX: camera.panX / factor, panY: camera.panY / factor };
}

/**
 * The nodes and links the map draws under the current filters.
 *
 * Every Worker in the exclusion set is dropped — the caller unions the Workers
 * hidden by filters with the Workers outside the Isolate neighbourhood. Ghosting never
 * affects visibility. A relationship survives only while both its ends do.
 * Endpoints are ids here: the simulation replaces them with node objects only
 * after this derivation.
 */
export function deriveVisibleGraph(
	nodes: readonly WorkerGraphNode[],
	links: readonly WorkerGraphLink[],
	excludedIds: ReadonlySet<string>
): { nodes: readonly WorkerGraphNode[]; links: readonly WorkerGraphLink[] } {
	const visibleNodes = nodes.filter((node) => !excludedIds.has(node.id));
	const visibleIds = new Set(visibleNodes.map((node) => node.id));
	const visibleLinks = links.filter(
		(link) => visibleIds.has(link.source) && visibleIds.has(link.target)
	);

	return { nodes: visibleNodes, links: visibleLinks };
}

const labelCap = 5;

/**
 * The workers that keep a name on the map. The selected and hovered workers are
 * never dropped, and the rest fill the cap by Relationship count, so the people
 * who hold the network together are the ones that stay legible.
 */
export function labelledWorkerIds(
	nodes: readonly WorkerGraphNode[],
	options: { selectedId?: string; hoveredId?: string; cap?: number } = {}
): Set<string> {
	const cap = options.cap ?? (nodes.length <= smallNetworkLimit ? nodes.length : labelCap);
	const ids = new Set<string>();
	if (options.selectedId) ids.add(options.selectedId);
	if (options.hoveredId) ids.add(options.hoveredId);
	if (ids.size >= cap) return ids;

	const ranked = [...nodes].sort((a, b) => b.relationshipCount - a.relationshipCount);
	for (const node of ranked) {
		if (ids.size >= cap) break;
		ids.add(node.id);
	}

	return ids;
}

/** Whether a Relationship stays inside one Grouping region or crosses between two. */
type LinkRegion = 'cross' | 'within';

/**
 * Reads every Relationship as crossing or staying within its Grouping regions, so
 * the bridges between groups can be drawn as the figure. Without a grouping there
 * are no regions, so every link is within.
 */
export function linkRegions(
	nodes: readonly WorkerGraphNode[],
	links: readonly WorkerGraphLink[],
	groupingAttribute: WorkerAttributeDefinition | undefined
): Map<string, LinkRegion> {
	const readings = new Map<string, LinkRegion>();
	if (!groupingAttribute) return readings;

	const regionOf = new Map(nodes.map((node) => [node.id, groupValue(node, groupingAttribute)]));

	for (const link of links) {
		const source = regionOf.get(linkEndId(link.source));
		const target = regionOf.get(linkEndId(link.target));
		readings.set(link.id, source !== undefined && source === target ? 'within' : 'cross');
	}

	return readings;
}

type DossierNeighbour = {
	id: string;
	name: string;
	assessment: WorkerGraphNode['assessment'];
	relationshipCount: number;
};

/** The selected worker's direct neighbours, alphabetized for the record card. */
export function dossierNeighbours(
	selectedId: string,
	adjacency: ReadonlyMap<string, ReadonlySet<string>>,
	nodesById: ReadonlyMap<string, WorkerGraphNode>
): DossierNeighbour[] {
	return [...(adjacency.get(selectedId) ?? [])]
		.flatMap((id) => {
			const node = nodesById.get(id);
			return node
				? [
						{
							id: node.id,
							name: node.name,
							assessment: node.assessment,
							relationshipCount: node.relationshipCount
						}
					]
				: [];
		})
		.sort((a, b) => a.name.localeCompare(b.name));
}
