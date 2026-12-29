<script lang="ts">
	import { choiceAttributes } from '#lib/domain-vocabulary.ts';
	import { confirmChange } from '#lib/shared/ui/confirm-change.ts';
	/**
	 * The Workers table's bulk toolbar: the one surface that acts on a whole selection.
	 *
	 * It is pinned under the table and only exists while the
	 * selection is non-empty. Every action commits through `core.changeWorkers` and reports
	 * the batch once so a single Undo puts all of it back.
	 */
	import { getWorkerEdits } from '../../worker-edits.ts';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';
	import { getEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import SaveStatus from '#lib/shared/ui/save-status.svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { assessmentColorFor } from '#lib/shared/workers/assessment.ts';
	import { storesList } from '#lib/shared/workers/select-mode.ts';
	import { normalizeForMatch } from '#lib/shared/text/text.ts';
	import {
		assessmentOptions,
		type AssessmentOption,
		type Language,
		type Worker
	} from '#lib/domain-vocabulary.ts';
	import {
		answerChoices,
		assessmentChoices,
		heldCategoryAnswerId,
		heldTagAnswerIds,
		holdsAnswer
	} from '../../answers.ts';
	import { bulkCopy } from '../../copy.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { core } from '#lib/client/generated/core.ts';
	import MergeDialog from '../../merge/merge-dialog.svelte';
	import DeleteConfirmDialog from './delete-confirm-dialog.svelte';
	import MenuSearch from '../filters/menu-search.svelte';
	import MinusIcon from '@lucide/svelte/icons/minus';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import CircleMinusIcon from '@lucide/svelte/icons/circle-minus';
	import { createDataTableActionState } from './action-state.svelte.ts';
	import { createBulkActions } from './bulk-actions.ts';
	import {
		multiPreviewState,
		singleChoicePreview,
		type MultiPreviewAction
	} from './bulk-preview.ts';
	import { createBulkStaging, MIXED } from './bulk-staging.svelte.ts';
	import type { DataTableEditReport } from '../features.ts';
	import type { WorkersSelection } from '../selection/selection.svelte.ts';

	type Props = {
		selection: WorkersSelection;
		workers: readonly Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		languages: readonly Language[];
		reportEdit: (report: DataTableEditReport) => void;
		/** Publishes pending batch errors to the table footer so the toolbar never shifts. */
		onErrorChange?: (message: string | null) => void;
		/** The bar's own element, measured for confirmation feedback. */
		barRef?: HTMLDivElement | null;
		/** A delete is starting: the table records the row so focus can land on its replacement. */
		onBeforeDelete?: (workerId: string) => void;
		/** A delete landed and its dialog closed: the table takes focus back from `<body>`. */
		onAfterDelete?: () => void;
		/** The bar is emptying itself (Clear): the table puts focus back in the grid. */
		onFocusReturn?: () => void;
	};

	let {
		selection,
		workers,
		attributes,
		languages,
		reportEdit,
		onErrorChange,
		barRef = $bindable(null),
		onBeforeDelete,
		onAfterDelete,
		onFocusReturn
	}: Props = $props();

	// Bulk changes work on answers to choose from. The merge dialog takes the whole list.
	const choices = $derived(choiceAttributes(attributes));

	const activeWorksite = getActiveWorksite();
	const edits = getWorkerEdits();

	/** The complete, count-aware copy this bar's batches report with. */
	const copy = bulkCopy();

	const actions = createBulkActions(
		{
			saveBatch: (changes) => core.changeWorkers({ changes }).then((r) => r.edit),
			refresh: () => activeWorksite.refresh()
		},
		copy
	);

	const actionState = createDataTableActionState();

	$effect(() => {
		onErrorChange?.(actionState.errorMessage || null);
	});

	// The Edit and Actions menus hold the body's pointer events while open; a
	// multi menu stays open across toggles (closeOnSelect is off), so a menu
	// left open after its batch lands reads as the whole app freezing in place.
	let editMenuOpen = $state(false);
	let actionsMenuOpen = $state(false);

	const staging = createBulkStaging({
		selected: () => selected,
		attributes: () => choices
	});

	$effect(() => {
		if (!editMenuOpen && !actionsMenuOpen) staging.clear();
	});

	$effect(() => {
		if (staging.isStale) staging.clear();
	});

	/** The view's edit model, so a batch saves open panel drafts before it starts. */
	const editModel = getEditModel();

	/** The selected Workers in Workers table order; the appliers close over this snapshot. */
	const selected = $derived(workers.filter((worker) => selection.isSelected(worker.id)));

	/** The two Workers the open merge dialog was started for. */
	let mergeTargets = $state<readonly [Worker, Worker] | null>(null);

	async function openMerge() {
		if (actionState.pending || selected.length !== 2) return;
		// An open editor's draft is saved first: a draft on either Worker blocks the merge.
		if (!(await editModel.flushDrafts())) return;
		const [first, second] = selected;
		if (selected.length === 2 && first && second) {
			actionsMenuOpen = false;
			mergeTargets = [first, second];
		}
	}

	let deleteOpen = $state(false);
	/**
	 * The batch the open Delete dialog describes. Frozen when it opens: the
	 * selection empties as the deletion lands, and a closing dialog must not
	 * relabel itself "Delete 0 workers?" on the way out.
	 */
	let deleteCount = $state(0);
	/** How many of that batch the filters hide; frozen with the count, for the same reason. */
	let deleteOutside = $state(0);
	/** What the Attributes chooser is narrowed to; choosing a field reveals its batch actions. */
	let attributeSearch = $state('');

	/** What Edit languages is narrowed to; the field only exists for a long list. */
	let languageSearch = $state('');
	/** Past this many Languages the menu is worth searching; shorter lists stay short. */
	const LANGUAGE_SEARCH_THRESHOLD = 8;
	const matchingLanguages = $derived(
		languages.filter((language) =>
			language.name.toLowerCase().includes(normalizeForMatch(languageSearch))
		)
	);

	function matchesSearch(name: string): boolean {
		return name.toLowerCase().includes(normalizeForMatch(attributeSearch));
	}

	const matchingAttributes = $derived(choices.filter((attribute) => matchesSearch(attribute.name)));

	/** The two fixed fields the Edit menu offers beside the Attributes. */
	const fieldEntries = [
		{
			id: 'assessment',
			name: m.workers_column_assessment(),
			label: m.workers_bulk_set_assessment()
		},
		{
			id: 'languages',
			name: m.workers_column_languages(),
			label: m.workers_bulk_edit_languages()
		}
	];

	/** Runs one batch and reports it once it has landed. */
	async function commit(
		fallback: string,
		build: () => Promise<DataTableEditReport>
	): Promise<boolean> {
		if (actionState.pending || selected.length === 0) return false;
		// What is being typed in the panel is saved first: a bulk edit must not
		// reload the Workers table out from under an open editor. A refused draft stops
		// the batch, exactly as it stops a selection change.
		if (!(await editModel.flushDrafts())) return false;

		let report: DataTableEditReport | null = null;
		const saved = await actionState.run(async () => {
			report = await build();
		}, fallback);

		const built = report as DataTableEditReport | null;
		if (saved && built) {
			reportEdit(built);
			if (!built.error && !built.refreshError) confirmChange(barRef);
			// The batch landed: hand the page back. A refused batch keeps the menu
			// open so the choice can be tried again.
			editMenuOpen = false;
			actionsMenuOpen = false;
		}
		return Boolean(saved && built);
	}

	function chooseAssessment(assessment: AssessmentOption) {
		void commit(copy.assessmentFailed(selected.length), () =>
			edits.setAssessmentForAll(selected, assessment)
		);
	}

	async function applyStaged() {
		const pending = staging.choice;
		if (!pending || staging.isStale || actionState.pending) return;
		let saved: boolean;
		if (pending.kind === 'language') {
			saved = await commit(copy.languagesFailed(selected.length), () =>
				pending.action === 'add'
					? actions.addLanguage(selected, pending.language)
					: actions.removeLanguage(selected, pending.language)
			);
		} else if (pending.kind === 'tag') {
			saved = await commit(copy.changeFailed(pending.attribute.name, selected.length), () =>
				pending.action === 'add'
					? actions.addTag(selected, pending.attribute, pending.answerId)
					: actions.removeTag(selected, pending.attribute, pending.answerId)
			);
		} else {
			saved = await commit(copy.setFailed(pending.attribute.name, selected.length), () =>
				actions.setCategoryValue(selected, pending.attribute, pending.answerId)
			);
		}
		if (saved) staging.clear();
	}

	/**
	 * The answer the selection shares. `mixed` is its own state: None is checked
	 * only when every selected Worker genuinely has no value for this Category.
	 */
	function categoryState(attribute: WorkerAttributeDefinition): { value: string; mixed: boolean } {
		const [first, ...rest] = selected;
		if (!first) return { value: '', mixed: false };

		const value = heldCategoryAnswerId(first, attribute);
		const shared = rest.every((worker) => heldCategoryAnswerId(worker, attribute) === value);
		return shared ? { value, mixed: false } : { value: MIXED, mixed: true };
	}

	/** Takes every value off the whole selection; Undo puts each Worker's own back. */
	function clearTags(attribute: WorkerAttributeDefinition) {
		void commit(copy.changeFailed(attribute.name, selected.length), () =>
			actions.clearTags(selected, attribute)
		);
	}

	/** The deletion landed, so the closing dialog hands focus to the table. */
	let deleted = false;

	function openDelete() {
		deleted = false;
		actionState.clearError();
		deleteCount = selected.length;
		deleteOutside = selection.outsideFilterCount;
		deleteOpen = true;
	}

	async function confirmDelete() {
		// Snapshot the batch: the selection empties as the deletion lands.
		const targets = selected;
		// The row is read now, while it is still in the table, so focus can follow the deletion.
		const first = targets[0]?.id;
		if (first) onBeforeDelete?.(first);
		// The dialog stays open while the batch is in flight, then hands the outcome back to
		// the bar, which surfaces it either way.
		try {
			deleted = await commit(copy.deleteFailed(deleteCount), () => actions.deleteWorkers(targets));
		} finally {
			deleteOpen = false;
		}
	}

	/** The bar may have emptied with the batch: focus goes to the grid rather than to `<body>`. */
	function focusAfterDelete(event: Event) {
		if (!deleted) return;
		event.preventDefault();
		onAfterDelete?.();
	}
</script>

{#snippet assessmentItems()}
	{#each assessmentChoices(assessmentOptions) as choice (choice.value)}
		<DropdownMenu.Item
			disabled={actionState.pending}
			onSelect={() => chooseAssessment(choice.value as AssessmentOption)}
		>
			<span class="flex items-center gap-2">
				<SwatchDot color={assessmentColorFor(choice.value as AssessmentOption)} />
				{choice.label}
			</span>
		</DropdownMenu.Item>
	{/each}
{/snippet}

{#snippet previewBadge(
	preview: ReturnType<typeof multiPreviewState>,
	singleDelta?: { losses: number; gains: number }
)}
	<span class="ml-auto flex shrink-0 items-center gap-1.5 text-xs">
		{#if singleDelta}
			{#if singleDelta.gains > 0}
				<span class="inline-flex items-center gap-1 font-medium text-state-success">
					<PlusIcon class="size-4 shrink-0" aria-hidden="true" />
					{m.workers_bulk_preview_add({ n: singleDelta.gains })}
				</span>
			{:else if singleDelta.losses > 0}
				<span class="inline-flex items-center gap-1 font-medium text-state-error">
					<CircleMinusIcon class="size-4 shrink-0" aria-hidden="true" />
					{m.workers_bulk_preview_remove({ n: singleDelta.losses })}
				</span>
			{:else}
				<span class="text-ink-3">{m.workers_bulk_preview_unchanged()}</span>
			{/if}
		{:else if preview.kind === 'add'}
			<span class="inline-flex items-center gap-1 font-medium text-state-success">
				<PlusIcon class="size-4 shrink-0" aria-hidden="true" />
				{m.workers_bulk_preview_add({ n: preview.count })}
			</span>
		{:else if preview.kind === 'remove'}
			<span class="inline-flex items-center gap-1 font-medium text-state-error">
				<CircleMinusIcon class="size-4 shrink-0" aria-hidden="true" />
				{m.workers_bulk_preview_remove({ n: preview.count })}
			</span>
		{:else if preview.kind === 'mixed'}
			<span class="inline-flex items-center gap-1 text-ink-2">
				<MinusIcon class="size-4 shrink-0" aria-hidden="true" />
				{m.workers_bulk_preview_mixed()}
			</span>
		{:else}
			<span class="text-ink-3">{m.workers_bulk_preview_unchanged()}</span>
		{/if}
	</span>
{/snippet}

{#snippet applyPreviewFooter(enabled: boolean)}
	<DropdownMenu.Separator />
	<div class="flex items-center justify-end gap-2 p-2">
		<Button
			type="button"
			size="sm"
			class="min-h-8 [@media(pointer:coarse)]:min-h-11"
			disabled={!enabled || staging.isStale || actionState.pending}
			onclick={() => void applyStaged()}
		>
			{m.workers_bulk_preview_apply()}
		</Button>
	</div>
{/snippet}

{#snippet languageItems()}
	{#if languages.length === 0}
		<div class="grid gap-0.5 px-2 py-1.5">
			<p class="text-sm text-ink-3">{m.workers_filter_nothing_set_up()}</p>
			<p class="text-sm text-ink-3">{m.workers_bulk_add_languages()}</p>
		</div>
	{:else}
		{#if languages.length > LANGUAGE_SEARCH_THRESHOLD}
			<MenuSearch label={m.workers_bulk_search_languages()} bind:value={languageSearch} />
		{/if}
		{#each matchingLanguages as language (language.id)}
			{@const heldCount = selected.filter((worker) =>
				worker.languages.includes(language.id)
			).length}
			{@const state = staging.languageState(language)}
			{@const action: MultiPreviewAction =
				staging.choice?.kind === 'language' && staging.choice.language.id === language.id ? staging.choice.action : 'none'}
			{@const preview = multiPreviewState(heldCount, selected.length, action)}
			<DropdownMenu.CheckboxItem
				class="group gap-2"
				checked={state === 'all'}
				indeterminate={state === 'some'}
				closeOnSelect={false}
				disabled={actionState.pending}
				onCheckedChange={() => staging.chooseLanguage(language)}
			>
				<span class="min-w-0 truncate">{language.name}</span>
				{@render previewBadge(preview)}
			</DropdownMenu.CheckboxItem>
		{:else}
			<div class="grid gap-0.5 px-2 py-1.5">
				<p class="text-sm text-ink-3">
					{m.workers_bulk_no_languages_match({ query: languageSearch.trim() })}
				</p>
			</div>
		{/each}
		{@render applyPreviewFooter(staging.choice?.kind === 'language')}
	{/if}
{/snippet}

{#snippet attributeActions(attribute: (typeof attributes)[number])}
	{#if attribute.answers === undefined || attribute.answers.length === 0}
		<div class="grid gap-0.5 px-2 py-1.5">
			<p class="text-sm text-ink-3">{m.workers_filter_nothing_set_up()}</p>
			<p class="text-sm text-ink-3">
				{m.workers_bulk_add_field_in_configuration({ field: attribute.name })}
			</p>
		</div>
	{:else if !storesList(attribute)}
		{@const state = categoryState(attribute)}
		{@const heldValues = selected.map((worker) => heldCategoryAnswerId(worker, attribute))}
		{@const categoryTarget =
			staging.choice?.kind === 'category' && staging.choice.attribute.id === attribute.id
				? staging.choice.answerId
				: null}
		{#if state.mixed && categoryTarget === null}
			<!-- A description, not a choice: nobody's answer is being reported as None. -->
			<DropdownMenu.Item disabled>
				<MinusIcon class="size-4 shrink-0" aria-hidden="true" />
				{m.workers_bulk_preview_mixed()}
			</DropdownMenu.Item>
			<DropdownMenu.Separator />
		{/if}
		<DropdownMenu.RadioGroup
			value={categoryTarget ?? state.value}
			onValueChange={(value) => staging.chooseCategory(attribute, value)}
		>
			{@const nonePreview =
				categoryTarget !== null ? singleChoicePreview(heldValues, categoryTarget, '') : undefined}
			<DropdownMenu.RadioItem value="" closeOnSelect={false} disabled={actionState.pending}>
				<span class="min-w-0 truncate">{m.common_none()}</span>
				{#if nonePreview}
					{@render previewBadge({ kind: 'unchanged', count: 0 }, nonePreview)}
				{/if}
			</DropdownMenu.RadioItem>
			{#each answerChoices(attribute) as option (option.value)}
				{@const optionPreview =
					categoryTarget !== null
						? singleChoicePreview(heldValues, categoryTarget, option.value)
						: undefined}
				<DropdownMenu.RadioItem
					value={option.value}
					closeOnSelect={false}
					disabled={actionState.pending}
				>
					<span class="min-w-0 truncate">{option.label}</span>
					{#if optionPreview}
						{@render previewBadge({ kind: 'unchanged', count: 0 }, optionPreview)}
					{/if}
				</DropdownMenu.RadioItem>
			{/each}
		</DropdownMenu.RadioGroup>
		{#if state.mixed}
			<DropdownMenu.Separator />
			<DropdownMenu.Item
				closeOnSelect={false}
				disabled={actionState.pending}
				onSelect={() => staging.chooseCategory(attribute, '')}
			>
				{m.workers_bulk_clear_for_all()}
			</DropdownMenu.Item>
		{/if}
		{@render applyPreviewFooter(
			staging.choice?.kind === 'category' && staging.choice.attribute.id === attribute.id
		)}
	{:else}
		{#each answerChoices(attribute) as option (option.value)}
			{@const heldCount = selected.filter((worker) =>
				holdsAnswer(worker, attribute, option.value)
			).length}
			{@const state = staging.tagState(attribute, option.value)}
			{@const action: MultiPreviewAction =
				staging.choice?.kind === 'tag' &&
				staging.choice.attribute.id === attribute.id &&
				staging.choice.answerId === option.value
					? staging.choice.action
					: 'none'}
			{@const preview = multiPreviewState(heldCount, selected.length, action)}
			<DropdownMenu.CheckboxItem
				class="group gap-2"
				checked={state === 'all'}
				indeterminate={state === 'some'}
				closeOnSelect={false}
				disabled={actionState.pending}
				onCheckedChange={() => staging.chooseTag(attribute, option.value)}
			>
				<span class="min-w-0 truncate">{option.label}</span>
				{@render previewBadge(preview)}
			</DropdownMenu.CheckboxItem>
		{/each}
		{#if selected.some((worker) => heldTagAnswerIds(worker, attribute).length > 0)}
			<DropdownMenu.Separator />
			<DropdownMenu.Item disabled={actionState.pending} onSelect={() => clearTags(attribute)}>
				{m.workers_bulk_clear_for_all()}
			</DropdownMenu.Item>
		{/if}
		{@render applyPreviewFooter(
			staging.choice?.kind === 'tag' && staging.choice.attribute.id === attribute.id
		)}
	{/if}
{/snippet}

{#snippet attributeChooser(withFields: boolean)}
	{#if choices.length === 0 && !withFields}
		<div class="grid gap-0.5 px-2 py-1.5">
			<p class="text-sm text-ink-3">{m.workers_filter_nothing_set_up()}</p>
			<p class="text-sm text-ink-3">{m.workers_bulk_add_attributes()}</p>
		</div>
	{:else}
		<MenuSearch label={m.workers_bulk_search_attributes()} bind:value={attributeSearch} />
		{#if withFields}
			<!-- Assessment and Languages are fields too, so the one Edit menu reaches every field. -->
			{#each fieldEntries.filter((entry) => matchesSearch(entry.name)) as entry (entry.id)}
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger>{entry.label}</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent collisionPadding={12} class="max-h-[50vh] overflow-y-auto">
						{#if entry.id === 'assessment'}
							{@render assessmentItems()}
						{:else}
							{@render languageItems()}
						{/if}
					</DropdownMenu.SubContent>
				</DropdownMenu.Sub>
			{/each}
		{/if}
		{#each matchingAttributes as attribute (attribute.id)}
			<DropdownMenu.Sub>
				<DropdownMenu.SubTrigger>
					{!storesList(attribute)
						? m.workers_bulk_set_field({ field: attribute.name })
						: m.workers_bulk_edit_field({ field: attribute.name })}
				</DropdownMenu.SubTrigger>
				<DropdownMenu.SubContent collisionPadding={12} class="max-h-[50vh] overflow-y-auto">
					{@render attributeActions(attribute)}
				</DropdownMenu.SubContent>
			</DropdownMenu.Sub>
		{:else}
			{#if !withFields || !fieldEntries.some((entry) => matchesSearch(entry.name))}
				<DropdownMenu.Group>
					<div class="grid gap-0.5 px-2 py-1.5">
						<p class="text-sm text-ink-3">
							{m.workers_bulk_no_attributes_match({ query: attributeSearch.trim() })}
						</p>
					</div>
				</DropdownMenu.Group>
			{/if}
		{/each}
	{/if}
{/snippet}

{#if selection.count > 0}
	<!-- Lives inside the filter bar's trailing action slot (4.04): crossfades with
         New worker and avoids duplicating the anchored worker-count readout. -->
	<div
		bind:this={barRef}
		data-testid="bulk-bar"
		aria-busy={actionState.pending}
		class="flex shrink-0 flex-nowrap items-center gap-2"
	>
		<!-- Compact container widths fold Edit/Merge/Delete into one Actions menu so search keeps 12rem. -->
		<DropdownMenu.Root bind:open={actionsMenuOpen}>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Button
						{...props}
						variant="outline"
						size="sm"
						tapTarget="wideCompact"
						class="shrink-0 lg:h-8 @[56rem]:hidden"
						disabled={actionState.pending}
					>
						{m.workers_bulk_actions()}
					</Button>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content align="end" collisionPadding={12} class="w-56">
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger>{m.workers_bulk_set_assessment()}</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent collisionPadding={12}
						>{@render assessmentItems()}</DropdownMenu.SubContent
					>
				</DropdownMenu.Sub>
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger>{m.workers_bulk_edit_languages()}</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent collisionPadding={12}
						>{@render languageItems()}</DropdownMenu.SubContent
					>
				</DropdownMenu.Sub>
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger>{m.workers_bulk_attribute()}</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent collisionPadding={12} class="w-64"
						>{@render attributeChooser(false)}</DropdownMenu.SubContent
					>
				</DropdownMenu.Sub>
				{#if selected.length === 2}
					<DropdownMenu.Item disabled={actionState.pending} onSelect={() => void openMerge()}>
						{m.workers_merge_action()}
					</DropdownMenu.Item>
				{/if}
				<DropdownMenu.Separator />
				<DropdownMenu.Item
					variant="destructive"
					disabled={actionState.pending}
					onSelect={openDelete}
				>
					{m.workers_bulk_delete()}
				</DropdownMenu.Item>
			</DropdownMenu.Content>
		</DropdownMenu.Root>

		<div class="hidden shrink-0 items-center gap-2 @[56rem]:flex">
			<DropdownMenu.Root bind:open={editMenuOpen}>
				<DropdownMenu.Trigger>
					{#snippet child({ props })}
						<Button
							{...props}
							variant="outline"
							size="sm"
							tapTarget="wideCompact"
							class="lg:h-8"
							disabled={actionState.pending}
						>
							{m.workers_bulk_edit()}
						</Button>
					{/snippet}
				</DropdownMenu.Trigger>
				<DropdownMenu.Content align="start" collisionPadding={12} class="w-64">
					{@render attributeChooser(true)}
				</DropdownMenu.Content>
			</DropdownMenu.Root>

			{#if selected.length === 2}
				<Button
					variant="outline"
					size="sm"
					tapTarget="wideCompact"
					class="lg:h-8"
					disabled={actionState.pending}
					onclick={() => void openMerge()}
				>
					{m.workers_merge_action()}
				</Button>
			{/if}

			<Button
				variant="outline"
				size="sm"
				tapTarget="wideCompact"
				class="border-state-error/40 text-state-error hover:bg-state-error/10 hover:text-state-error lg:h-8"
				disabled={actionState.pending}
				onclick={openDelete}
			>
				{m.workers_bulk_delete()}
			</Button>
		</div>

		<Button
			variant="outline"
			size="sm"
			tapTarget="wideCompact"
			class="shrink-0 lg:h-8"
			aria-label={m.workers_clear_selection()}
			disabled={actionState.pending}
			onclick={() => {
				selection.clear();
				// The bar unmounts with the selection: focus goes back to the grid, not `<body>`.
				onFocusReturn?.();
			}}
		>
			<span class="@[56rem]:hidden">{m.workers_clear()}</span><span class="hidden @[56rem]:inline"
				>{m.workers_clear_selection()}</span
			>
		</Button>

		{#if actionState.errorMessage && !onErrorChange}
			<p class="basis-full text-xs" role="alert">
				<SaveStatus state="failed">{actionState.errorMessage}</SaveStatus>
			</p>
		{/if}
	</div>
{/if}

<DeleteConfirmDialog
	bind:open={deleteOpen}
	subject={copy.count(deleteCount)}
	pending={actionState.pending}
	onConfirm={confirmDelete}
	onCloseAutoFocus={focusAfterDelete}
>
	{#if deleteOutside > 0}
		{m.workers_delete_outside({ count: deleteOutside })}
	{/if}
	{m.workers_delete_workers_body()}
</DeleteConfirmDialog>

{#if mergeTargets}
	<MergeDialog
		workers={mergeTargets}
		{attributes}
		onMerged={reportEdit}
		onClose={() => (mergeTargets = null)}
	/>
{/if}
