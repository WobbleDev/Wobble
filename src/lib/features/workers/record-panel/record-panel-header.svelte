<script lang="ts">
	/**
	 * The panel header: the Worker's Name as the region's h2, made editable where it
	 * is shown, and the Assessment under it as the same dropdown the table cell uses,
	 * then the Worker's Email and Phone as two lines.
	 */
	import { assessmentColorFor } from '#lib/shared/workers/assessment.ts';
	import { assessmentOptions, type AssessmentOption } from '#lib/domain-vocabulary.ts';
	import type { Snippet } from 'svelte';
	import type { Worker, WorkerTextField } from '#lib/domain-vocabulary.ts';
	import DataTableOptionCell from '../data-table/columns/option-cell.svelte';
	import RecordPanelField from './record-panel-field.svelte';
	import RecordPanelContact from './record-panel-contact.svelte';
	import WorkerIdentity from '#lib/shared/workers/worker-identity.svelte';
	import { getEditModel } from '../edit-model.svelte.ts';
	import type { DataTableEditReport } from '../data-table/features.ts';
	import ChevronLeftIcon from '@lucide/svelte/icons/chevron-left';
	import ChevronRightIcon from '@lucide/svelte/icons/chevron-right';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { assessmentChoices } from '../answers.ts';
	import { m } from '#lib/paraglide/messages.js';

	type CohortNav = {
		position: number | null;
		total: number;
		hasPrevious: boolean;
		hasNext: boolean;
		onPrevious: () => void;
		onNext: () => void;
	};

	let {
		worker,
		onUpdateField,
		onUpdateAssessment,
		cohort = null,
		refresh,
		onSaved,
		actions: surfaceActions
	}: {
		worker: Worker;
		/** Writes one of the Worker's free-text fields; the core validates it. */
		onUpdateField: (workerId: string, field: WorkerTextField, value: string) => Promise<void>;
		/** Writes the Worker's Assessment. */
		onUpdateAssessment: (workerId: string, assessment: AssessmentOption) => Promise<void>;
		cohort?: CohortNav | null;
		refresh: () => Promise<void>;
		onSaved?: (report: DataTableEditReport) => void;
		/** A surface's own controls (the sheet's Close). */
		actions?: Snippet;
	} = $props();

	/** A refused write reports where every other failed write does. */
	const editModel = getEditModel();

	/** The Assessment write, bound to this Worker by value (see ticket 25). */
	function saveAssessment(workerId: string) {
		return (assessment: string) => onUpdateAssessment(workerId, assessment as AssessmentOption);
	}

	/** The field's write, bound to this Worker by value (see ticket 25). */
	function saveField(workerId: string, field: WorkerTextField) {
		return (value: string) => onUpdateField(workerId, field, value);
	}
</script>

<header class="shrink-0 border-b border-rule px-4 pt-3 pb-2">
	<!-- One editor per Worker: a selection change closes whoever's was open. -->
	{#key worker.id}
		<WorkerIdentity name={worker.name} assessment={worker.assessment} wrapActions>
			{#snippet nameSlot()}
				<RecordPanelField
					title
					label={m.workers_field_name()}
					fieldKind="name"
					editLabel={m.workers_edit_name()}
					editValueLabel={(value) => m.workers_edit_name_value({ value })}
					value={worker.name}
					placeholder={m.workers_add_name()}
					workerName={worker.name}
					draftKey="name"
					onSave={saveField(worker.id, 'name')}
					{refresh}
					{onSaved}
				/>
			{/snippet}
			{#snippet actions()}
				{#if cohort}
					<nav
						aria-label={m.workers_cohort_nav()}
						class="flex shrink-0 items-center gap-0.5 self-center text-xs"
					>
						<Button
							type="button"
							variant="ghost"
							size="icon-xs"
							aria-label={m.workers_cohort_previous()}
							disabled={!cohort.hasPrevious}
							onclick={cohort.onPrevious}
						>
							<ChevronLeftIcon class="size-3.5" />
						</Button>
						{#if cohort.position !== null}
							<span class="num px-1 text-ink-2">
								{m.workers_cohort_position({ position: cohort.position, total: cohort.total })}
							</span>
						{/if}
						<Button
							type="button"
							variant="ghost"
							size="icon-xs"
							aria-label={m.workers_cohort_next()}
							disabled={!cohort.hasNext}
							onclick={cohort.onNext}
						>
							<ChevronRightIcon class="size-3.5" />
						</Button>
					</nav>
				{/if}
				<div class="flex shrink-0 items-center gap-1">
					{@render surfaceActions?.()}
				</div>
			{/snippet}
			{#snippet assessmentSlot()}
				<!-- The cell's own control, colour dots included. `px-2`
				     absorbs the trigger's negative margin, so the value lines up with the
				     Name above it and the button never widens the header. -->
				<DataTableOptionCell
					type="single"
					showChevron
					workerId={worker.id}
					workerName={worker.name}
					label={m.workers_field_assessment()}
					actionLabel={m.workers_assessment_action()}
					selected={worker.assessment}
					options={assessmentChoices(assessmentOptions)}
					swatch={assessmentColorFor(worker.assessment)}
					swatchFor={(option) => assessmentColorFor(option as AssessmentOption)}
					onUpdate={saveAssessment(worker.id)}
					onFailed={(message) => editModel.fail(message)}
					{onSaved}
					{refresh}
					fallbackMessage={m.workers_assessment_save_failed()}
					invalidMessage={m.workers_assessment_invalid()}
				/>
			{/snippet}
		</WorkerIdentity>
	{/key}
	<!-- Under the close button's row, not beside it, so a value gets the panel's full width. -->
	<div class="mt-1">
		<RecordPanelContact {worker} {onUpdateField} {refresh} {onSaved} />
	</div>
</header>
