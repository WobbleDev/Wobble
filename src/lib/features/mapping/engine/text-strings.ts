import { buildBucketTree } from '../layout/graph-analysis.ts';
import { regionKey, subRegionKey } from '../layout/graph-layout.ts';
import { mapLabelText } from '../labels/graph-label-placement.ts';
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import type { WorkerGraphNode } from './graph.ts';
import type { NoAnswerWords } from './types.ts';

/**
 * The strings the composition reserves room for: the names that stand at rest
 * and the group headings with their counts. Selection, hover and search are
 * not in it.
 */
export function textStringsOf(input: {
	layoutNodes: readonly WorkerGraphNode[];
	restingLabelIds: Iterable<string>;
	composes: boolean;
	groupingAttribute: WorkerAttributeDefinition | undefined;
	subGroupingAttribute: WorkerAttributeDefinition | undefined;
	noAnswer: NoAnswerWords;
}) {
	const { layoutNodes, groupingAttribute, subGroupingAttribute, noAnswer } = input;
	const byId = new Map(layoutNodes.map((node) => [node.id, node]));
	const names = [...input.restingLabelIds].flatMap((id) => {
		const node = byId.get(id);
		return node ? [{ id, text: mapLabelText(node.name) }] : [];
	});
	const headings =
		input.composes && groupingAttribute
			? buildBucketTree(layoutNodes, groupingAttribute, subGroupingAttribute, noAnswer).flatMap(
					(bucket) => [
						{
							key: regionKey(bucket.value),
							label: bucket.label,
							count: bucket.count,
							child: false
						},
						...bucket.subGroups.map((sub) => ({
							key: subRegionKey(bucket.value, sub.value),
							label: sub.label,
							count: sub.count,
							child: true
						}))
					]
				)
			: [];
	return { names, headings, key: JSON.stringify([names, headings]) };
}
