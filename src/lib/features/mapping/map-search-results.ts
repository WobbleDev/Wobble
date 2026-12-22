import type { Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { answerDisplayLabel } from '#lib/shared/workers/answer-path.ts';
import { heldIds } from '#lib/shared/workers/select-mode.ts';
import { workerNameForSearch } from '#lib/shared/workers/name-search.ts';

/** The most results the list names; a longer match narrows by typing more. */
export const searchResultLimit = 12;

export type SearchResult = {
	id: string;
	name: string;
	assessment: Worker['assessment'];
	/** The first answer the Worker holds to the first Attribute that has one; '' when none. */
	detail: string;
	/** True when the current view does not draw this Worker. */
	hidden: boolean;
};

/** The Workers whose name holds the search text, in the Worker order, with whether each is drawn. */
export function searchResults(input: {
	query: string;
	workers: readonly Worker[];
	attributes: readonly WorkerAttributeDefinition[];
	drawnIds: ReadonlySet<string>;
}): { results: SearchResult[]; matchedIds: string[] } {
	const query = workerNameForSearch(input.query);
	if (!query) return { results: [], matchedIds: [] };

	const matches = input.workers.filter((worker) =>
		workerNameForSearch(worker.name).includes(query)
	);
	const results = matches.slice(0, searchResultLimit).map((worker) => ({
		id: worker.id,
		name: worker.name,
		assessment: worker.assessment,
		detail: distinguishingAnswer(worker, input.attributes),
		hidden: !input.drawnIds.has(worker.id)
	}));
	// The canvas spotlights every match, including those beyond the list limit.
	return { results, matchedIds: matches.map((worker) => worker.id) };
}

function distinguishingAnswer(
	worker: Worker,
	attributes: readonly WorkerAttributeDefinition[]
): string {
	for (const attribute of attributes) {
		const [first] = heldIds(worker.attributes[attribute.id]);
		if (first) return answerDisplayLabel(attribute.answers, first);
	}
	return '';
}
