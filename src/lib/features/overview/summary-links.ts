import { resolve } from '$app/paths';
import type { ResolvedPathname } from '$app/types';
import type { AssessmentOption, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { writeWorkerFilters } from '#lib/shared/workers/worker-filters.ts';
import { withQuery, withSearch } from '#lib/shared/app/navigation.ts';
import { remainderIdentity } from '#lib/shared/workers/answer-hierarchy.ts';
import type { AgitationMatrixRow, GroupReading } from './support-summary.ts';

/**
 * The identity of one displayed group: enough to write its exact predicate, and
 * shared by the Support rows and the Agitations headings so both drill the same
 * cohort.
 */
type GroupPredicate = Pick<GroupReading, 'attributeId' | 'answerId' | 'noValue' | 'remainder'>;

/**
 * One Support group's Workers: the recipe the group row uses, so a group name opens
 * exactly its cohort — a named answer by its id, the system no-value group by the
 * Attribute's no-answer condition, and the exact remainder by its system identity
 * rather than the parent's subtree. Display text never identifies the destination.
 */
export function groupHref(reading: GroupPredicate): ResolvedPathname {
	if (reading.noValue) return withQuery(resolve('/workers'), { missing: reading.attributeId });
	const value = reading.remainder
		? remainderIdentity(reading.attributeId, reading.answerId)
		: reading.answerId;
	return withQuery(resolve('/workers'), { f: `${reading.attributeId}:${value}` });
}

/**
 * One bar segment's Workers: the group's cohort (as `groupHref` reads it) narrowed to one
 * standing through the Workers table's Assessment facet. With no group the segment spans
 * the whole Worksite, so only the standing remains.
 */
export function segmentHref(
	group: GroupPredicate | undefined,
	assessment: AssessmentOption
): ResolvedPathname {
	const answers = new Map<string, readonly string[]>();
	const exactAnswers = new Map<string, readonly string[]>();
	const missing = new Set<string>();
	if (group?.noValue) missing.add(group.attributeId);
	else if (group && group.remainder) exactAnswers.set(group.attributeId, [group.answerId]);
	else if (group) answers.set(group.attributeId, [group.answerId]);
	return withSearch(
		resolve('/workers'),
		writeWorkerFilters(new URLSearchParams(), {
			answers,
			missing,
			exactAnswers,
			columns: new Map([['assessment', [assessment]]]),
			agitations: new Set()
		})
	);
}

/**
 * One Agitation's holders across the whole Worksite, optionally narrowed to a single
 * displayed group's exact predicate (so a remainder or no-value row cannot reopen an
 * unrelated cohort).
 */
function wholeWorksiteAgitationHref(agitationId: string, group?: GroupPredicate): ResolvedPathname {
	const answers = new Map<string, readonly string[]>();
	const exactAnswers = new Map<string, readonly string[]>();
	const missing = new Set<string>();
	if (group?.noValue) missing.add(group.attributeId);
	else if (group && group.remainder) exactAnswers.set(group.attributeId, [group.answerId]);
	else if (group) answers.set(group.attributeId, [group.answerId]);
	return withSearch(
		resolve('/workers'),
		writeWorkerFilters(new URLSearchParams(), {
			answers,
			missing,
			exactAnswers,
			columns: new Map(),
			agitations: new Set([agitationId])
		})
	);
}

/** An All cell opens the Agitation's full holder count. */
export function matrixAllHref(
	agitationId: string,
	_attributes: readonly WorkerAttributeDefinition[]
): ResolvedPathname {
	void _attributes;
	return wholeWorksiteAgitationHref(agitationId);
}

/** A matrix cell opens its group's holders of one Agitation, as the summary's cells do. */
export function matrixCellHref(
	row: Pick<AgitationMatrixRow, 'attributeId' | 'answerId' | 'noValue' | 'remainder'>,
	agitationId: string,
	_attributes: readonly WorkerAttributeDefinition[]
): ResolvedPathname {
	void _attributes;
	return wholeWorksiteAgitationHref(agitationId, {
		attributeId: row.attributeId,
		answerId: row.answerId,
		...(row.noValue ? { noValue: true } : {}),
		...(row.remainder ? { remainder: true } : {})
	});
}
