/**
 * Turning the Worksite's Workers and their Relationships into the nodes and ties the
 * map draws.
 */
import type {
	Worker,
	WorkerAttributeDefinition,
	WorkerAttributeValues
} from '#lib/domain-vocabulary.ts';
import { answerDisplayLabel } from '#lib/shared/workers/answer-path.ts';
import { heldIds, storesList } from '#lib/shared/workers/select-mode.ts';
import type { NoAnswerWords } from './types.ts';

export type WorkerGraphNode = {
	id: string;
	name: string;
	assessment: Worker['assessment'];
	/** Each Worker's answer ids per Attribute; the map reads answers by id, never text. */
	attributes: WorkerAttributeValues;
	/** The recorded Language ids, so the map can mark and name them without another lookup. */
	languages?: readonly string[];
	relationshipCount: number;
};

export type WorkerGraphLink = {
	id: string;
	source: string;
	target: string;
	value: number;
};

function buildRelationships(workerRecords: readonly Worker[]) {
	const validIds = new Set(workerRecords.map((worker) => worker.id));
	const links: WorkerGraphLink[] = [];
	const linkIds = new Set<string>();

	for (const worker of workerRecords) {
		for (const relatedWorkerId of worker.relationships) {
			if (!validIds.has(relatedWorkerId)) {
				throw new Error(
					`Worker "${worker.id}" has a relationship to unknown worker "${relatedWorkerId}".`
				);
			}
			if (worker.id === relatedWorkerId) {
				throw new Error(`Worker "${worker.id}" cannot be related to itself.`);
			}

			const [source, target] =
				worker.id < relatedWorkerId ? [worker.id, relatedWorkerId] : [relatedWorkerId, worker.id];
			const id = JSON.stringify([source, target]);
			if (linkIds.has(id)) continue;

			linkIds.add(id);
			links.push({ id, source, target, value: 1 });
		}
	}

	return links;
}

function buildNodes(workerRecords: readonly Worker[], links: readonly WorkerGraphLink[]) {
	const relationshipCounts = new Map<string, number>();
	for (const link of links) {
		relationshipCounts.set(link.source, (relationshipCounts.get(link.source) ?? 0) + 1);
		relationshipCounts.set(link.target, (relationshipCounts.get(link.target) ?? 0) + 1);
	}

	return workerRecords.map((worker): WorkerGraphNode => ({
		id: worker.id,
		name: worker.name,
		assessment: worker.assessment,
		attributes: Object.fromEntries(
			Object.entries(worker.attributes).map(([id, held]) => [
				id,
				Array.isArray(held) ? [...held] : held
			])
		),
		languages: [...worker.languages],
		relationshipCount: relationshipCounts.get(worker.id) ?? 0
	}));
}

export function buildWorkerGraph(workerRecords: readonly Worker[]) {
	const links = buildRelationships(workerRecords);
	const nodes = buildNodes(workerRecords, links);

	return { nodes, links };
}

export function linkEndId(endpoint: string | { id: string }): string {
	return typeof endpoint === 'string' ? endpoint : endpoint.id;
}

/**
 * The answer id a Worker holds for a Category, or `''` when it holds none. Grouping
 * and hidden values identify an answer by this id, never by its text.
 */
export function groupValue(
	node: Pick<WorkerGraphNode, 'attributes'>,
	attribute?: WorkerAttributeDefinition
): string {
	if (!attribute) return '';

	const held = node.attributes?.[attribute.id];
	// The layout projects a Worker's value into one region id, whatever the Attribute's kind,
	// so a plain string names the group for either cardinality.
	if (typeof held === 'string') return held;
	if (!Array.isArray(held)) return '';
	const storesList =
		attribute.kind === 'tag' ||
		attribute.answers.some(
			(answer) =>
				answer.mode === 'multi' && attribute.answers.some((other) => other.parentId === answer.id)
		);
	if (!storesList) return '';
	return held.find((id): id is string => typeof id === 'string' && id !== '') ?? '';
}

/**
 * A bucket holding the workers with no answer is still a bucket, and reads by the
 * shared no-value rule: No followed by the Attribute's current configured name.
 */
export function bucketLabel(
	value: string,
	attribute: WorkerAttributeDefinition,
	noAnswer: NoAnswerWords
): string {
	if (value !== '') {
		const configured = attribute.answers.find((answer) => answer.id === value)?.value;
		if (configured) return configured;
	}

	// The page's no-answer reading; the collision description follows the text
	// that is actually displayed, so a renamed Attribute still reads correctly.
	return noAnswer.label(attribute.name);
}

/**
 * A Worker's answers to one Attribute as display text, read through their ids. A
 * Category gives one text and a Tag a list, the shapes `formatValue` already takes.
 * A label shared by another branch keeps its path, as everywhere else in the
 * interface, so the record never names two different answers the same way.
 */
export function answerDisplay(
	attribute: WorkerAttributeDefinition,
	values: WorkerAttributeValues | undefined
): string | string[] {
	const held = values?.[attribute.id];
	if (attribute.kind === 'text') return typeof held === 'string' ? held : '';
	const display = (id: string): string =>
		attribute.answers.some((answer) => answer.id === id)
			? answerDisplayLabel(attribute.answers, id)
			: '';
	if (!storesList(attribute)) {
		return display(heldIds(held)[0] ?? '');
	}
	return heldIds(held)
		.map(display)
		.filter((text) => text !== '');
}

/**
 * The two degrees of a Worker's neighbourhood: their direct neighbours first,
 * then the neighbours of those. Insertion order preserves adjacency order.
 */
export function isolatedDegrees(
	adjacency: ReadonlyMap<string, ReadonlySet<string>>,
	rootId: string
): { firstDegree: Set<string>; secondDegree: Set<string> } {
	const firstDegree = new Set(adjacency.get(rootId) ?? []);
	const secondDegree = new Set<string>();
	for (const id of firstDegree) {
		for (const neighbour of adjacency.get(id) ?? []) {
			if (neighbour !== rootId && !firstDegree.has(neighbour)) {
				secondDegree.add(neighbour);
			}
		}
	}

	return { firstDegree, secondDegree };
}
