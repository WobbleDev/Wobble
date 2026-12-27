/**
 * Full-worksite valid-placement grouping adapter for the solver (M4/M5).
 *
 * Eligibility/availability gating stays in `readGrouping` on the displayed (filtered)
 * workers. Once `activeGrouping` is available for the displayed set, this computes
 * the solver's layout set and `SolverGroupingSpec` over every worker in the worksite
 * so toggling filters that keep the grouping valid yields the exact same nodes,
 * region ordering, and world placement. Filtered-out workers who are ambiguous or
 * unresolved under the grouping (or active sub-grouping) are omitted rather than
 * placed under an arbitrary answer.
 */
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import type { WorkerGraphNode } from '../engine/graph.ts';
import type { SolverGroupingRegion, SolverGroupingSpec } from '../solver/network-graph.ts';
import { cellsForWorker, frontierView, regionOrder } from './grouping-cells.ts';
import type { AvailableGrouping, Cell, FrontierView } from './grouping-types.ts';

export type GroupingPlacementInput = {
	allNodes: readonly WorkerGraphNode[];
	activeGrouping: AvailableGrouping;
	primaryAttribute: WorkerAttributeDefinition;
	expandedIds?: Iterable<string>;
	subAttribute?: WorkerAttributeDefinition;
	expandedSubIds?: Iterable<string>;
};

export type GroupingPlacement = {
	nodes: WorkerGraphNode[];
	spec: SolverGroupingSpec;
};

function toSolverRegion(cell: Cell): SolverGroupingRegion {
	return {
		key: cell.key,
		label: cell.description ? `${cell.label} (${cell.description})` : cell.label
	};
}

function orderedSolverRegions(
	attribute: WorkerAttributeDefinition,
	view: FrontierView,
	regionCells: ReadonlyMap<string, Cell>
): SolverGroupingRegion[] {
	return [...regionCells.values()]
		.sort(
			(first, second) =>
				regionOrder(attribute, view, first.key) - regionOrder(attribute, view, second.key) ||
				first.key.localeCompare(second.key)
		)
		.map(toSolverRegion);
}

/**
 * Builds the full-worksite valid-placement node set and `SolverGroupingSpec` for an
 * already-available primary grouping (and its paired sub-grouping when available).
 * Does not mutate `allNodes` or any node object.
 */
export function buildGroupingPlacement(input: GroupingPlacementInput): GroupingPlacement {
	const {
		allNodes,
		activeGrouping,
		primaryAttribute,
		expandedIds = [],
		subAttribute,
		expandedSubIds = []
	} = input;

	const primaryById = new Map(primaryAttribute.answers.map((answer) => [answer.id, answer]));
	const primaryView = frontierView(primaryAttribute, expandedIds);

	const activeSub =
		subAttribute && activeGrouping.subGrouping?.status === 'available' ? subAttribute : undefined;
	const subById = activeSub
		? new Map(activeSub.answers.map((answer) => [answer.id, answer]))
		: undefined;
	const subView = activeSub ? frontierView(activeSub, expandedSubIds) : undefined;

	const nodes: WorkerGraphNode[] = [];
	const regionOf = new Map<string, { group: string; subGroup?: string }>();
	const primaryRegionCells = new Map<string, Cell>();
	const secondaryRegionCells = new Map<string, Cell>();

	for (const node of allNodes) {
		const { cells, unresolved } = cellsForWorker(node, primaryAttribute, primaryById, primaryView);
		if (unresolved.length > 0 || cells.length !== 1) continue;
		const primaryCell = cells[0];

		if (activeSub && subById && subView) {
			const { cells: subCells, unresolved: subUnresolved } = cellsForWorker(
				node,
				activeSub,
				subById,
				subView
			);
			if (subUnresolved.length > 0 || subCells.length !== 1) continue;
			const secondaryCell = subCells[0];

			nodes.push(node);
			regionOf.set(node.id, { group: primaryCell.key, subGroup: secondaryCell.key });
			primaryRegionCells.set(primaryCell.key, primaryCell);
			secondaryRegionCells.set(secondaryCell.key, secondaryCell);
			continue;
		}

		nodes.push(node);
		regionOf.set(node.id, { group: primaryCell.key });
		primaryRegionCells.set(primaryCell.key, primaryCell);
	}

	const primaryRegions = orderedSolverRegions(primaryAttribute, primaryView, primaryRegionCells);

	const spec: SolverGroupingSpec = {
		primaryKey: primaryAttribute.id,
		primaryLabel: primaryAttribute.name,
		primaryRegions,
		...(activeSub && subView
			? {
					secondaryKey: activeSub.id,
					secondaryLabel: activeSub.name,
					secondaryRegions: orderedSolverRegions(activeSub, subView, secondaryRegionCells)
				}
			: {}),
		regionOf
	};

	return { nodes, spec };
}
