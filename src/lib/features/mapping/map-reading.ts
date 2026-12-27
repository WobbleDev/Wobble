/**
 * What the map reads from the Workers table: Assessment and Support counts.
 */
import type { Worker } from '#lib/domain-vocabulary.ts';

/**
 * The Mapping's organizing reading, counted in one place.
 *
 * The key and any other surface that states a distribution read this function,
 * so the arithmetic cannot drift between them. Support is the glossary's reading:
 * Leader, Activist and Supporter counted against every worker, the Unassessed included.
 */

type Assessed = Pick<Worker, 'assessment'>;

type AssessmentCounts = Record<string, number>;

/** How many workers hold each standing, including Unassessed. */
export function assessmentCounts(workers: readonly Assessed[]): AssessmentCounts {
	const counts: AssessmentCounts = {};
	for (const worker of workers) {
		counts[worker.assessment] = (counts[worker.assessment] ?? 0) + 1;
	}
	return counts;
}
