// Where to start on a change, one entry per topic: `npm run context -- <name>` prints it
// (context.ts). context.spec.ts fails when a file, symbol, npm script or test file named
// here goes missing, so a rename updates the entry in the same change.

export interface ContextEntry {
	/** The code that does the job: where it sits, its file and a symbol in that file. */
	owners: { part: string; file: string; symbol: string }[];
	/** The screens a change can show up on. */
	screens: string[];
	/** What must stay true, each with the test file that checks it. */
	rules: { rule: string; test: string }[];
	/** Focused test commands for the owners, run from the repository root. */
	tests: string[];
}

export const entries: Record<string, ContextEntry> = {
	'workers.assessment': {
		owners: [
			{
				part: 'save, refresh and Undo',
				file: 'src/lib/features/workers/worker-edits.ts',
				symbol: 'createWorkerEdits'
			},
			{
				part: 'table cell',
				file: 'src/lib/features/workers/data-table/columns/columns.ts',
				symbol: 'setAssessment'
			},
			{
				part: 'record panel',
				file: 'src/lib/features/workers/record-panel/record-panel-header.svelte',
				symbol: 'setAssessment'
			},
			{
				part: 'bulk action',
				file: 'src/lib/features/workers/data-table/bulk-actions/bulk-bar.svelte',
				symbol: 'chooseAssessment'
			},
			{
				part: 'confirms in the cell',
				file: 'src/lib/features/workers/data-table/columns/option-cell.svelte',
				symbol: 'run'
			},
			{ part: 'page', file: 'src/routes/workers/+page.svelte', symbol: 'setWorkerEdits' },
			{
				part: 'reload after a save',
				file: 'src/lib/shared/app/active-worksite.ts',
				symbol: 'createActiveWorksite'
			},
			{
				part: 'client',
				file: 'src/lib/client/worker-writes-api.ts',
				symbol: 'updateWorkerAssessment'
			},
			{
				part: 'core',
				file: 'crates/wobble-core/src/operations/workers/edit.rs',
				symbol: 'edit_worker'
			},
			{
				part: 'rule',
				file: 'crates/wobble-core/src/domain/assessment.rs',
				symbol: 'AssessmentOption'
			}
		],
		screens: ['Workers', 'Overview', 'Mapping'],
		rules: [
			{
				rule: 'one edit reloads the data once',
				test: 'e2e/workers-write-requests.spec.ts'
			},
			{
				rule: 'Undo restores the Worker that was edited, even after another is selected',
				test: 'e2e/workers-record-panel.spec.ts'
			},
			{ rule: 'one bulk Undo restores the whole batch', test: 'e2e/bulk-actions.spec.ts' },
			{
				rule: 'unknown values are refused',
				test: 'crates/wobble-core/src/worker_request_tests.rs'
			},
			{
				rule: 'a failed save keeps the value, and a failed Undo can be retried',
				test: 'e2e/operation-feedback.spec.ts'
			},
			{ rule: 'the save message reads in Spanish', test: 'e2e/i18n-workers.spec.ts' }
		],
		tests: [
			'npm run preview:scenario -- workers-filtered',
			'npm run test:unit -- --run src/lib/features/workers/worker-edits.spec.ts src/lib/features/workers/data-table/columns/columns.spec.ts src/lib/features/workers/data-table/columns/columns.characterization.spec.ts src/lib/features/workers/data-table/bulk-actions/bulk-actions.spec.ts src/lib/client/workers-api.characterization.spec.ts',
			'npm run test:e2e:regular -- e2e/workers-write-requests.spec.ts e2e/workers-record-panel.spec.ts e2e/bulk-actions.spec.ts e2e/operation-feedback.spec.ts e2e/i18n-workers.spec.ts',
			'cargo test -p wobble-core --lib -- worker_request::tests service::tests'
		]
	}
};
