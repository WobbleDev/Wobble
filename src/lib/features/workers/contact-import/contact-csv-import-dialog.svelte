<script lang="ts">
	import { tick } from 'svelte';
	import CheckIcon from '@lucide/svelte/icons/check';
	import FileSpreadsheetIcon from '@lucide/svelte/icons/file-spreadsheet';
	import CircleCheckIcon from '@lucide/svelte/icons/circle-check';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { getWorksiteDataset } from '#lib/client/dataset-api.ts';
	import { core } from '#lib/client/generated/core.ts';
	import { TEXT_ATTRIBUTE_MAX_CHARS } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';
	import { filterParamsKey } from '../data-table/filters/url-filters.svelte.ts';
	import {
		blankPhoneSummary,
		contactImportAction,
		contactImportComplete,
		duplicateRowSummary,
		skippedRowSummary
	} from '../copy.ts';
	import { createContactImport, type ImportError } from './contact-import-model.svelte.ts';
	import ContactCsvMapping from './contact-csv-mapping.svelte';
	import ContactCsvReview from './contact-csv-review.svelte';
	import { diagnosticsCsv, templateCsv } from './csv-import-review.ts';
	import { downloadText } from './download-text.ts';
	import { openCreatedWorkers } from './open-created-workers.ts';

	type Props = {
		open?: boolean;
		onClose?: () => void;
	};

	let { open = $bindable(false), onClose }: Props = $props();

	const activeWorksite = getActiveWorksite();
	const model = createContactImport({
		async snapshot() {
			const dataset = await getWorksiteDataset();
			return {
				worksiteId: dataset.worksite?.id ?? null,
				worksiteName: dataset.worksite?.name ?? '',
				attributes: dataset.attributes,
				workers: dataset.workers.map(({ id, name, email, phone }) => ({ id, name, email, phone }))
			};
		},
		importRows: (contacts, attributeIds) =>
			core.importWorkers({ contacts, attributeIds }).then((r) => r.value),
		refresh: () => activeWorksite.refresh(),
		async openCreated(worksiteId, ids) {
			openCreatedWorkers(
				worksiteId,
				ids,
				filterParamsKey(new URLSearchParams(window.location.search))
			);
			open = false;
			onClose?.();
			await goto(resolve('/workers'));
		}
	});

	let fileInput = $state<HTMLInputElement | null>(null);
	let uploadHeadingEl = $state<HTMLHeadingElement | null>(null);
	let mappingHeadingEl = $state<HTMLHeadingElement | null>(null);
	let reviewHeadingEl = $state<HTMLHeadingElement | null>(null);
	let completeHeadingEl = $state<HTMLHeadingElement | null>(null);
	let editMappingButtonEl = $state<HTMLButtonElement | null>(null);
	let restoreEditFocus = $state(false);
	let lastStage = $state(model.stage);

	$effect(() => {
		const nextStage = model.stage;
		if (!open) {
			lastStage = nextStage;
			return;
		}
		if (nextStage === lastStage) return;
		lastStage = nextStage;
		const shouldRestoreEdit = restoreEditFocus && nextStage === 'review';
		restoreEditFocus = false;
		void tick().then(() => {
			if (shouldRestoreEdit && editMappingButtonEl) {
				editMappingButtonEl.focus();
				return;
			}
			const heading =
				nextStage === 'upload'
					? uploadHeadingEl
					: nextStage === 'mapping'
						? mappingHeadingEl
						: nextStage === 'review'
							? reviewHeadingEl
							: completeHeadingEl;
			heading?.focus();
		});
	});

	function errorText(error: ImportError) {
		switch (error.code) {
			case 'parse':
				return m.workers_import_parse_error({ row: error.row });
			case 'empty':
				return m.workers_import_empty();
			case 'not_utf8':
				return m.workers_import_not_utf8();
			case 'read_failed':
				return m.workers_import_read_failed();
			case 'stale_vocabulary':
				return m.workers_import_stale();
			case 'import_failed':
				return m.workers_import_failed();
		}
	}

	function handleFileChange(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		if (file) void model.chooseFile(file);
		input.value = '';
	}

	function handleCancelMappingEdit() {
		restoreEditFocus = true;
		model.cancelMappingEdit();
	}

	function handleReviewRows() {
		const hadReview = model.draftSource === 'review';
		const opened = model.reviewRows();
		if (opened && hadReview && !model.pendingMappingReset) {
			restoreEditFocus = true;
		}
	}

	function handleConfirmApplyMapping() {
		restoreEditFocus = false;
		model.confirmApplyMapping();
	}

	function downloadProblems() {
		downloadText(
			'import-problems.csv',
			diagnosticsCsv(model.rows, {
				row: m.workers_import_diag_row(),
				column: m.workers_import_diag_column(),
				problem: m.workers_import_diag_problem(),
				columns: { name: m.workers_import_diag_name(), phone: m.workers_import_diag_phone() },
				attributeName: (id) =>
					model.attributes.find((attribute) => attribute.id === id)?.name ?? '',
				problems: {
					name_required: m.workers_import_problem_name_required(),
					phone_not_ten_digits: m.workers_import_not_ten_digits(),
					possible_duplicate: m.workers_import_problem_possible_duplicate(),
					unknown_value: m.workers_import_problem_unknown_value(),
					ambiguous_value: m.workers_import_problem_ambiguous_value(),
					select_mode: m.workers_import_problem_select_mode(),
					trailing_backslash: m.workers_import_problem_trailing_backslash(),
					invalid_escape: m.workers_import_problem_invalid_escape(),
					empty_path_segment: m.workers_import_problem_empty_path_segment(),
					text_too_long: m.workers_import_problem_text_too_long({ max: TEXT_ATTRIBUTE_MAX_CHARS })
				}
			})
		);
	}

	function downloadTemplate() {
		downloadText(
			'contacts-template.csv',
			templateCsv([
				m.workers_import_table_name(),
				m.workers_import_table_phone(),
				m.workers_import_table_email()
			])
		);
	}

	const stages = $derived([
		{ id: 'upload', label: m.workers_import_step_file() },
		{ id: 'mapping', label: m.workers_import_step_mapping() },
		{ id: 'review', label: m.workers_import_review_step() },
		{ id: 'complete', label: m.workers_import_step_complete() }
	]);
	const currentStep = $derived(stages.findIndex(({ id }) => id === model.stage));
	const activeStepLabel = $derived(stages[currentStep]?.label ?? '');
	const replaceFileMessage = $derived(
		model.decisionRowCount === 1
			? m.workers_import_replace_file_one()
			: m.workers_import_replace_file_many({ n: model.decisionRowCount })
	);
	const resetDecisionsMessage = $derived(
		model.decisionRowCount === 1
			? m.workers_import_reset_decisions_one()
			: m.workers_import_reset_decisions_many({ n: model.decisionRowCount })
	);
</script>

<Dialog.Root
	bind:open
	onOpenChange={(nextOpen) => {
		if (!nextOpen) {
			model.cancelPendingRead();
			onClose?.();
		}
	}}
>
	<!-- Cancel and Done already dismiss; only mapping and review have no other way out but Escape. -->
	<Dialog.Content
		class={[
			'grid max-h-[calc(100dvh-2rem)] w-[calc(100%-2rem)] min-w-0 grid-rows-[auto_minmax(0,1fr)_auto] gap-0 overflow-hidden p-0',
			model.stage === 'review'
				? 'sm:max-w-4xl'
				: model.stage === 'mapping'
					? 'sm:max-w-2xl'
					: 'sm:max-w-xl'
		].join(' ')}
		showCloseButton={model.stage === 'review' || model.stage === 'mapping'}
	>
		<Dialog.Header class="shrink-0 gap-1.5 px-(--overlay-inset) pt-(--overlay-inset) text-start">
			<Dialog.Title>{m.workers_import_title()}</Dialog.Title>
			<Dialog.Description class="sr-only">{m.workers_import_description()}</Dialog.Description>
			<p class="mt-2 flex items-baseline gap-2 text-xs font-medium text-ink min-[28rem]:hidden">
				<span class="tabular-nums">{m.workers_import_step_progress({ step: currentStep + 1 })}</span
				>
				<span class="text-ink-3" aria-hidden="true">·</span>
				<span>{activeStepLabel}</span>
			</p>
			<ol class="mt-2 hidden grid-cols-4 gap-1.5 text-xs font-medium text-ink-3 min-[28rem]:grid">
				{#each stages as step, index (step.id)}
					<li
						aria-current={model.stage === step.id ? 'step' : undefined}
						class={[
							'flex items-center gap-1 border-b-2 pb-2',
							index <= currentStep ? 'border-ink text-ink' : 'border-rule'
						].join(' ')}
					>
						{#if index < currentStep}
							<CheckIcon class="size-3.5 shrink-0" aria-hidden="true" />
						{:else}
							<span class="tabular-nums">{index + 1}</span>
						{/if}
						<span class="truncate">{step.label}</span>
					</li>
				{/each}
			</ol>
		</Dialog.Header>

		{#if model.stage === 'complete'}
			<div class="grid min-h-0 gap-4 overflow-y-auto overscroll-contain p-(--overlay-inset)">
				<h2
					bind:this={completeHeadingEl}
					tabindex="-1"
					class="text-base font-medium outline-none focus-visible:rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
				>
					{m.workers_import_step_complete()}
				</h2>
				<div class="flex items-start gap-3">
					<CircleCheckIcon class="size-6 shrink-0 text-ink" />
					<p role="status" class="leading-relaxed">
						{contactImportComplete(model.result?.imported ?? 0)}
						{#if model.committedBlankPhones > 0}
							{blankPhoneSummary(model.committedBlankPhones)}
						{/if}
						{#if model.committedSkipped > 0}
							{skippedRowSummary(model.committedSkipped)}
						{/if}
						{#if model.committedDuplicateCount > 0}
							{duplicateRowSummary(model.committedDuplicateCount)}
						{/if}
					</p>
				</div>
				{#if model.refreshFailed}
					<div class="flex flex-wrap items-center gap-3">
						<p class="text-sm text-destructive" role="alert">{m.workers_import_refresh_failed()}</p>
						<Button
							type="button"
							variant="outline"
							size="sm"
							class="min-h-tap md:min-h-8"
							disabled={model.refreshing}
							onclick={() => void model.retryRefresh()}
						>
							{m.configuration_retry_refresh()}
						</Button>
					</div>
				{/if}
			</div>
			<Dialog.Footer
				class="shrink-0 flex-wrap gap-2 border-t border-rule px-(--overlay-inset) pt-3 pb-[max(var(--overlay-inset),env(safe-area-inset-bottom,0px))] sm:items-center"
			>
				<Button
					type="button"
					variant="outline"
					class="min-h-tap md:min-h-8"
					onclick={() => model.reset()}
				>
					{m.workers_import_another()}
				</Button>
				{#if model.committedDuplicateCount > 0 && !model.refreshFailed}
					<Button
						type="button"
						variant="outline"
						class="min-h-tap md:min-h-8"
						onclick={() => void model.continueToDuplicates()}
					>
						{m.workers_import_view_duplicates()}
					</Button>
				{/if}
				{#if (model.result?.created.length ?? 0) > 0 && !model.refreshFailed}
					<Button
						type="button"
						class="min-h-tap md:min-h-8"
						onclick={() => void model.continueToWorkers()}
					>
						{m.workers_import_view_workers()}
					</Button>
				{/if}
				<Dialog.Close>{m.common_done()}</Dialog.Close>
			</Dialog.Footer>
		{:else}
			<div class="min-h-0 overflow-y-auto overscroll-contain p-(--overlay-inset)">
				{#if model.stage === 'upload'}
					<h2
						bind:this={uploadHeadingEl}
						tabindex="-1"
						class="mb-2 text-base font-medium outline-none focus-visible:rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
					>
						{m.workers_import_step_file()}
					</h2>
					<p class="mb-4 text-sm text-muted-foreground">{m.workers_import_description()}</p>
					<div class="grid gap-3">
						<!-- The visible Button is the control; this label names and describes it, not the hidden input. -->
						<p id="contact-csv-file-label" class="label leading-none">
							{m.workers_import_label()}
						</p>
						<!-- The native input is hidden; the outline Button is its visible face. -->
						<div
							class="flex min-w-0 items-center gap-3 rounded-surface border border-dashed border-rule bg-inset p-4"
						>
							<FileSpreadsheetIcon class="size-5 shrink-0 text-ink-3" />
							<!-- Kept raw: a visually hidden file input; the Button beside it is its visible trigger. -->
							<input
								bind:this={fileInput}
								id="contact-csv-file"
								type="file"
								accept=".csv,text/csv"
								class="sr-only"
								tabindex="-1"
								aria-labelledby="contact-csv-file-label"
								onchange={handleFileChange}
								disabled={model.reading}
							/>
							<Button
								type="button"
								variant="outline"
								class="min-h-tap md:min-h-8"
								aria-describedby="contact-csv-file-label"
								disabled={model.reading}
								onclick={() => fileInput?.click()}
							>
								{m.workers_import_choose()}
							</Button>
							<span class="min-w-0 truncate text-sm"
								>{model.fileName || m.workers_import_no_file()}</span
							>
						</div>
						<p class="text-sm text-muted-foreground">{m.workers_import_headers_hint()}</p>
						<div>
							<Button
								type="button"
								variant="outline"
								size="sm"
								class="min-h-tap md:min-h-8"
								onclick={downloadTemplate}
							>
								{m.workers_import_template()}
							</Button>
						</div>
						{#if model.reading}
							<p class="text-sm text-muted-foreground" role="status">
								{m.workers_import_reading()}
							</p>
						{/if}
					</div>
				{:else if model.stage === 'mapping'}
					<ContactCsvMapping
						fileName={model.fileName}
						worksiteName={model.worksiteName}
						headers={model.headers}
						columns={model.draftMapping.columns}
						samples={model.draftSamples}
						onColumn={model.setDraftColumn}
						attributes={model.attributes}
						attributeColumns={model.draftMapping.attributeColumns}
						attributeSamples={model.draftAttributeSamples}
						onAttributeColumn={model.setDraftAttributeColumn}
						mappedCount={model.draftMappedCount}
						bind:headingEl={mappingHeadingEl}
					/>
				{:else}
					<ContactCsvReview
						fileName={model.fileName}
						worksiteName={model.worksiteName}
						headerCount={model.headers.length}
						mappedCount={model.mappedCount}
						columns={model.columns}
						onEditMapping={() => model.editMapping()}
						rows={model.rows}
						view={model.view}
						filter={model.filter}
						onFilter={model.setFilter}
						onPage={model.setPage}
						skippedCount={model.skippedCount}
						validContactCount={model.acceptedCount}
						problemRowCount={model.problemRowCount}
						undecidedCount={model.undecidedCount}
						onDownloadProblems={downloadProblems}
						attributes={model.attributes}
						attributeColumns={model.attributeColumns}
						onDecideAttribute={model.decideAttribute}
						onDecideDuplicate={model.decideDuplicate}
						onDecideAllAttributes={model.decideAllAttributes}
						onDecideAllDuplicates={model.decideAllDuplicates}
						bind:headingEl={reviewHeadingEl}
						bind:editMappingButtonEl
					/>
				{/if}
				{#if model.error}
					<p class="mt-3 text-sm text-destructive" role="alert">{errorText(model.error)}</p>
				{/if}
			</div>

			<Dialog.Footer
				class="shrink-0 flex-wrap gap-2 border-t border-rule px-(--overlay-inset) pt-3 pb-[max(var(--overlay-inset),env(safe-area-inset-bottom,0px))] sm:items-center"
			>
				{#if model.stage === 'review'}
					{#if model.undecidedCount > 0}
						<p class="me-auto text-sm font-medium text-destructive tabular-nums" role="status">
							{model.undecidedCount === 1
								? m.workers_import_undecided_one()
								: m.workers_import_undecided_many({ count: model.undecidedCount })}
						</p>
					{/if}
					<Button
						type="button"
						variant="outline"
						class="min-h-tap md:min-h-8"
						onclick={() => model.back()}
						disabled={model.importing}
					>
						{m.workers_import_back()}
					</Button>
					<Button
						type="button"
						class="min-h-tap md:min-h-8"
						onclick={() => void model.commit()}
						disabled={model.importing || model.acceptedCount === 0 || model.undecidedCount > 0}
					>
						{model.importing
							? m.workers_import_importing()
							: contactImportAction(model.acceptedCount)}
					</Button>
				{:else if model.stage === 'mapping'}
					{#if model.draftSource === 'review'}
						<Button
							type="button"
							variant="outline"
							class="min-h-tap md:min-h-8"
							onclick={handleCancelMappingEdit}
						>
							{m.common_cancel()}
						</Button>
					{/if}
					<Button
						type="button"
						variant="outline"
						class="min-h-tap md:min-h-8"
						onclick={() => model.back()}
					>
						{m.workers_import_back()}
					</Button>
					<Button
						type="button"
						class="min-h-tap md:min-h-8"
						onclick={handleReviewRows}
						disabled={!model.canReview}
					>
						{m.workers_import_review_rows()}
					</Button>
				{:else}
					<Dialog.Close disabled={model.reading}>{m.common_cancel()}</Dialog.Close>
					{#if model.hasFile}
						<Button
							type="button"
							class="min-h-tap md:min-h-8"
							disabled={model.reading}
							onclick={() => model.continueToMapping()}
						>
							{m.workers_import_continue()}
						</Button>
					{/if}
				{/if}
			</Dialog.Footer>
		{/if}
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root
	open={model.pendingReplace !== null}
	onOpenChange={(nextOpen) => {
		if (!nextOpen) model.cancelReplaceFile();
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{replaceFileMessage}</AlertDialog.Title>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel onclick={() => model.cancelReplaceFile()}>
				{m.common_cancel()}
			</AlertDialog.Cancel>
			<AlertDialog.Action onclick={() => model.confirmReplaceFile()}>
				{m.workers_import_replace_file_confirm()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
	open={model.pendingMappingReset}
	onOpenChange={(nextOpen) => {
		if (!nextOpen) model.cancelApplyMapping();
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{resetDecisionsMessage}</AlertDialog.Title>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel onclick={() => model.cancelApplyMapping()}>
				{m.workers_import_keep_editing()}
			</AlertDialog.Cancel>
			<AlertDialog.Action onclick={handleConfirmApplyMapping}>
				{m.workers_import_apply_mapping()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
