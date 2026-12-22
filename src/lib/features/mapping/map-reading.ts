/**
 * What the map reads from the Workers table: Assessment and Support counts, and how many
 * Workers each region holds.
 */
import type { Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { buildBucketTree } from './layout/graph-analysis.ts';
import { regionKey, subRegionKey } from './layout/graph-layout.ts';
import type { WorkerGraphNode } from './engine/graph.ts';
import { noAnswerWords } from './map-view-model.ts';

/**
 * The Mapping's organizing reading, counted in one place.
 *
 * The key, the region labels and any other surface that states a distribution
 * read these functions, so the arithmetic cannot drift between them. Support is
 * the glossary's reading: Leader, Activist and Supporter counted against every
 * worker, the Unassessed included.
 */

type Assessed = Pick<Worker, 'assessment'>;

export type AssessmentCounts = Record<string, number>;

/** How many workers hold each standing, including Unassessed. */
export function assessmentCounts(workers: readonly Assessed[]): AssessmentCounts {
	const counts: AssessmentCounts = {};
	for (const worker of workers) {
		counts[worker.assessment] = (counts[worker.assessment] ?? 0) + 1;
	}
	return counts;
}

/**
 * The member count of every drawn region and sub-region, keyed the way the
 * layout keys them. The Unanswered region is a region like any other, so a group
 * with no answer still carries its own count.
 */
export function regionCounts(
	nodes: readonly WorkerGraphNode[],
	groupingAttribute: WorkerAttributeDefinition | undefined,
	subGroupingAttribute: WorkerAttributeDefinition | undefined
): Map<string, number> {
	const counts = new Map<string, number>();
	if (!groupingAttribute) return counts;

	for (const group of buildBucketTree(
		nodes,
		groupingAttribute,
		subGroupingAttribute,
		noAnswerWords
	)) {
		counts.set(regionKey(group.value), group.count);
		if (!subGroupingAttribute) continue;
		for (const subGroup of group.subGroups) {
			counts.set(subRegionKey(group.value, subGroup.value), subGroup.count);
		}
	}

	return counts;
}
