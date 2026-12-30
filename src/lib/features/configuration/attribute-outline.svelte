<script lang="ts">
	import {
		outlineMarker,
		outlineDisclosure,
		outlineRing,
		outlineRail
	} from '#lib/features/configuration/outline-styles.ts';
	import { tick, untrack } from 'svelte';
	import type { AnswerReorder } from './answer-reorder.svelte.ts';
	import { createAttributeNameEdit } from './attribute-name-edit.svelte.ts';
	import type { AttributePlacement } from './attribute-placement.svelte.ts';
	import GripVerticalIcon from '@lucide/svelte/icons/grip-vertical';
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import Trash2Icon from '@lucide/svelte/icons/trash-2';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { cn } from '#lib/utils.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import { kindMode } from '#lib/shared/workers/select-mode.ts';
	import { countAnswerPopulation } from '#lib/shared/workers/worker-population.ts';
	import {
		attributeTypeChoices,
		attributeTypeHelp,
		attributeTypeLabel,
		toWorkerAttributeDefinition,
		type AttributeAnswerDraft,
		type AttributeDraft
	} from './attribute-draft.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { getAttributeOptionError, hasChildAnswers } from './attribute-validation.ts';
	import { visibleValues, type ValueTextCheck } from './configuration-draft.ts';
	import AnswerOutline, { type AnswerActions } from './answer-outline.svelte';
	import AttributeTools from './attribute-tools.svelte';
	import ParentRemovalChoice from './parent-removal-choice.svelte';
	import OutlineCount from './outline-count.svelte';
	import { fold } from '#lib/shell/fold-motion.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { findAbbreviationCollision } from './abbreviation-draft.ts';
	import { answerDisplayLabel } from '#lib/shared/workers/answer-path.ts';
	import { scrollOutlineRowIntoView, washOutlineRow } from './outline-motion.ts';

	/**
	 * One Attribute as a treeitem: its own row (name, kind, counts) and, when unfolded,
	 * its answers nested under guide lines plus the Attribute's own settings.
	 * Counts read saved Worker data against the draft's hierarchy, so moving or nesting
	 * an answer regroups them before anything is saved.
	 */
	type Props = {
		attribute: AttributeDraft;
		placement: AttributePlacement;
		answerReorder: AnswerReorder;
		expanded: boolean;
		expandedIds: ReadonlySet<string>;
		saving: boolean;
		workers: readonly Worker[];
		focusedId: string | null;
		onToggleExpanded: (id: string) => void;
		allAttributes: readonly AttributeDraft[];
		/** Whether the Attribute is already saved. */
		saved: boolean;
		onRequestDelete: (id: string) => void;
		onMoveAttribute: (id: string, direction: -1 | 1) => boolean;
		onAddOption: (attribute: AttributeDraft, parentId?: string, value?: string) => string | null;
		onFocusRow: (id: string) => void;
		onRemoveOption: (attributeId: string, optionId: string, removeBranch?: boolean) => void;
		onRenameOption: (attributeId: string, optionId: string, text: string) => ValueTextCheck;
		abbreviationShown: (answer: AttributeAnswerDraft) => string;
		onEditAbbreviation: (attributeId: string, answerId: string, text: string) => void;
		onDuplicateOption: (
			attributeId: string,
			optionId: string,
			foldingText: string,
			survivorId: string
		) => void;
		onMoveAnswer: (attributeId: string, optionId: string, parentId: string) => void;
		/** The Attribute drag in progress, shared so the target row can draw the drop line. */
		reorder: { id: string; targetId: string | null; after: boolean } | null;
		onStartReorder: (event: PointerEvent, id: string) => void;
		/**
		 * List and detail: this row sits in the list column and its values fill the detail
		 * column beside it. Off, the values nest under the row as a tree (narrow widths,
		 * or more than one Attribute unfolded).
		 */
		detail?: boolean;
		/** Reports the detail block's height (0 when it is folded or not beside the list). */
		onDetailHeight?: (id: string, height: number) => void;
	};

	let {
		attribute,
		placement,
		answerReorder,
		expanded,
		expandedIds,
		saving,
		workers,
		focusedId,
		onToggleExpanded,
		allAttributes,
		saved,
		onRequestDelete,
		onMoveAttribute,
		onAddOption,
		onFocusRow,
		onRemoveOption,
		onRenameOption,
		abbreviationShown,
		onEditAbbreviation,
		onDuplicateOption,
		onMoveAnswer,
		reorder,
		onStartReorder,
		detail = false,
		onDetailHeight
	}: Props = $props();

	/** The detail block floats beside the list, so the tree needs its height to make room. */
	let detailHeight = $state(0);
	$effect(() => {
		const height = detail && expanded ? detailHeight : 0;
		// The report writes the editor's own state: read nothing back from it here.
		untrack(() => onDetailHeight?.(attribute.id, height));
	});
	$effect(() => {
		const id = attribute.id;
		return () => untrack(() => onDetailHeight?.(id, 0));
	});

	const answers = $derived(visibleValues(attribute.answers));
	const roots = $derived(answers.filter((answer) => !answer.parentId));
	const definition = $derived(toWorkerAttributeDefinition(attribute));
	const counts = $derived(
		countAnswerPopulation(workers, {
			...definition,
			answers: answers.map((answer) => ({
				id: answer.id,
				value: answer.value,
				...(answer.parentId ? { parentId: answer.parentId } : {})
			}))
		})
	);
	const attributeType = $derived(attributeTypeLabel(attribute.type));
	const typeHelp = $derived(attributeTypeHelp(attribute.type));
	/** A text holds no values: it has a name, a place in the order and a delete. */
	const isText = $derived(attribute.type === 'text');
	const workersWithText = $derived(
		isText ? workers.filter((worker) => Boolean(worker.attributes[attribute.id])).length : 0
	);
	const workersAnswering = $derived(isText ? workersWithText : counts.workersAnswering);
	const typeOptions = $derived(attributeTypeChoices(attribute, saved));
	/** The Type the compact row's control switches to next. */
	const nextType = $derived(
		typeOptions[(typeOptions.indexOf(attribute.type) + 1) % typeOptions.length]
	);
	const displayName = $derived(attribute.name || m.configuration_attribute_untitled());
	const accessibleName = $derived(`${displayName}, ${attributeType}`);
	const expandable = $derived(!isText);
	/** Arrow keys on the handle step the Attribute one place. */
	function reorderKeydown(event: KeyboardEvent) {
		if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
		event.preventDefault();
		onMoveAttribute(attribute.id, event.key === 'ArrowUp' ? -1 : 1);
	}

	const reordering = $derived(reorder?.id === attribute.id);
	const dropEdge = $derived(
		reorder?.targetId === attribute.id ? (reorder.after ? 'bottom' : 'top') : null
	);

	/** The parent answer whose removal is waiting on a choice for its children. */
	let pendingRemovalId = $state('');
	/** Newly created answer waiting to enter its name editor, with superseding token and composer origin. */
	let createdEntry = $state<{
		id: string;
		token: number;
		origin: { kind: 'root' } | { kind: 'child'; parentId: string };
	} | null>(null);
	let reopenChildComposer = $state<{ parentId: string; token: number } | null>(null);
	let createdFocusToken = 0;

	async function enterCreatedAnswer(
		id: string,
		origin: { kind: 'root' } | { kind: 'child'; parentId: string }
	) {
		const token = ++createdFocusToken;
		createdEntry = { id, token, origin };
		await tick();
		if (token !== createdFocusToken) return;
		const row = document.querySelector<HTMLElement>(`[role="treeitem"][data-row-id="${id}"]`);
		if (!row) return;
		scrollOutlineRowIntoView(row, reducedMotion());
		const face = row.firstElementChild instanceof HTMLElement ? row.firstElementChild : row;
		washOutlineRow(face, reducedMotion());
	}

	function returnToOriginComposer(id: string) {
		const entry = createdEntry;
		if (!entry || entry.id !== id) return false;
		const origin = entry.origin;
		createdEntry = null;
		createdFocusToken++;
		if (origin.kind === 'root') {
			void tick().then(() => document.getElementById(`${attribute.id}-new-option`)?.focus());
			return true;
		}
		reopenChildComposer = { parentId: origin.parentId, token: ++createdFocusToken };
		return true;
	}

	function clearCreatedEntry(id: string) {
		if (createdEntry?.id === id) {
			createdEntry = null;
			createdFocusToken++;
		}
	}

	// Scope or expansion switch supersedes any pending auto-edit focus.
	$effect(() => {
		void attribute.id;
		void expanded;
		createdFocusToken++;
		createdEntry = null;
	});

	let nameButton = $state<HTMLButtonElement>();
	const nameEdit = createAttributeNameEdit({
		get attribute() {
			return attribute;
		},
		get allAttributes() {
			return allAttributes;
		},
		focusButton: () => nameButton?.focus()
	});

	function requestRemove(optionId: string) {
		if (hasChildAnswers(attribute, optionId)) {
			pendingRemovalId = optionId;
			return;
		}
		onRemoveOption(attribute.id, optionId);
	}

	function changeType(next: AttributeDraft['type']) {
		// The Attribute's setting governs only its top level (ADR 0043): a value with
		// sub-values and no mode of its own keeps the mode it has been following.
		const following = kindMode(attribute.type);
		for (const answer of attribute.answers) {
			if (!answer.mode && hasChildAnswers(attribute, answer.id)) answer.mode = following;
		}
		attribute.type = next;
	}

	const answerActions: AnswerActions = {
		get pendingRemovalId() {
			return pendingRemovalId;
		},
		hasError: (answer) => Boolean(getAttributeOptionError(attribute, answer)),
		onRename: (answerId, text) => onRenameOption(attribute.id, answerId, text),
		abbreviationShown: (answer) => abbreviationShown(answer),
		onAbbreviation: (answerId, text) => onEditAbbreviation(attribute.id, answerId, text),
		collisionName(answer) {
			const match = findAbbreviationCollision(answer, answers, abbreviationShown);
			return match ? answerDisplayLabel(answers, match.id) : '';
		},
		onDuplicate: (answerId, text, survivorId) =>
			onDuplicateOption(attribute.id, answerId, text, survivorId),
		onRequestRemove: requestRemove,
		onAddChild: (answerId, value) => {
			const id = onAddOption(attribute, answerId, value);
			const error = id ? '' : attribute.newOptionError;
			// A child refusal belongs to its own composer, not the Attribute's foot field.
			attribute.newOptionError = '';
			return { id, error };
		},
		onChildCreated: (id, parentId) => void enterCreatedAnswer(id, { kind: 'child', parentId }),
		createdEditToken: (answerId) => (createdEntry?.id === answerId ? createdEntry.token : 0),
		reopenComposerToken: (parentId) =>
			reopenChildComposer?.parentId === parentId ? reopenChildComposer.token : 0,
		onCommitCreatedEnter: (answerId) => returnToOriginComposer(answerId),
		onCancelCreatedEdit: (answerId) => {
			clearCreatedEntry(answerId);
			return false;
		},
		get reorder() {
			return answerReorder;
		},
		removalChoice
	};

	const rowColumns =
		'grid-cols-[1.5rem_minmax(0,1fr)_3.5rem_var(--row-actions-w)] @max-[20rem]:grid-cols-[2.75rem_minmax(0,1fr)_3rem_var(--row-actions-w)]';

	/** List and detail: a click on the row's own space selects it; its controls keep their own clicks. */
	function selectFromRow(event: MouseEvent) {
		if (!detail || saving) return;
		if ((event.target as HTMLElement).closest('button, input, a')) return;
		onToggleExpanded(attribute.id);
	}

	/** The type as a control in list and detail: each side names what it is or switches to. */
	const typeChoices = $derived(
		[
			{
				type: 'category' as const,
				short: m.configuration_type_single_short(),
				long: m.domain_category(),
				help: m.configuration_single_select_help()
			},
			{
				type: 'tag' as const,
				short: m.configuration_type_multi_short(),
				long: m.domain_tag(),
				help: m.configuration_multi_select_help()
			},
			{
				type: 'text' as const,
				short: m.domain_text(),
				long: m.domain_text(),
				help: m.configuration_text_help()
			}
		].filter((choice) => typeOptions.includes(choice.type))
	);
</script>

{#snippet removalChoice(parent: AttributeAnswerDraft)}
	<ParentRemovalChoice
		attributeId={attribute.id}
		{parent}
		{answers}
		onRemoveOption={(optionId, removeBranch) =>
			onRemoveOption(attribute.id, optionId, removeBranch)}
		onMoveAnswer={(optionId, parentId) => onMoveAnswer(attribute.id, optionId, parentId)}
		onClose={() => (pendingRemovalId = '')}
	/>
{/snippet}

{#snippet reorderHandle(extra: string)}
	<button
		type="button"
		data-testid="attribute-reorder"
		data-action="reorder"
		class={cn(
			`flex size-7 shrink-0 touch-none items-center justify-center rounded-sm text-ink-3 transition-colors group-hover/row:bg-inset group-hover/row:text-ink hover:bg-chip focus-visible:bg-inset focus-visible:ring-2 focus-visible:ring-focus disabled:opacity-30 max-md:size-tap coarse:size-tap ${reordering ? 'cursor-grabbing' : 'cursor-grab'}`,
			extra
		)}
		aria-label={m.configuration_attribute_reorder_handle({ name: displayName })}
		title={m.configuration_attribute_reorder_handle({ name: displayName })}
		disabled={saving}
		onpointerdown={(event) => onStartReorder(event, attribute.id)}
		onkeydown={reorderKeydown}
	>
		<GripVerticalIcon class="size-3.5" />
	</button>
{/snippet}

{#snippet deleteButton(extra: string)}
	<button
		type="button"
		class={cn(
			'flex shrink-0 items-center justify-center rounded-sm text-ink-3 hover:bg-state-error/10 hover:text-state-error focus-visible:text-state-error focus-visible:ring-2 focus-visible:ring-focus max-md:min-h-tap max-md:min-w-tap coarse:min-h-tap coarse:min-w-tap [@media(hover:hover)]:opacity-0 [@media(hover:hover)]:group-focus-within/row:opacity-100 [@media(hover:hover)]:group-hover/row:opacity-100',
			extra
		)}
		aria-label={m.configuration_delete_named({
			name: attribute.name || m.configuration_attribute_fallback()
		})}
		title={m.configuration_delete_named({
			name: attribute.name || m.configuration_attribute_fallback()
		})}
		disabled={saving}
		onclick={() => onRequestDelete(attribute.id)}
	>
		<Trash2Icon class="size-4" />
	</button>
{/snippet}

{#snippet dropLine(position: string)}
	<span
		aria-hidden="true"
		data-testid="placement-drop-indicator"
		class={`pointer-events-none absolute right-2 z-10 flex items-center gap-1 ${position}`}
	>
		<span class={outlineMarker}></span>
		<span class="h-0.5 flex-1 rounded-control bg-action"></span>
	</span>
{/snippet}

{#snippet nameEditor(heading: boolean)}
	{#if nameEdit.editing}
		<Input
			bind:value={nameEdit.draft}
			class={cn(
				'min-h-8 min-w-0 flex-1 px-2 py-1 text-sm max-md:min-h-tap md:min-h-8 coarse:min-h-tap',
				heading && 'text-base font-semibold'
			)}
			aria-label={m.configuration_attribute_name()}
			aria-invalid={Boolean(nameEdit.error)}
			aria-describedby={nameEdit.error ? `${attribute.id}-name-error` : undefined}
			{@attach (node) => {
				node.focus();
				node.select();
			}}
			oninput={nameEdit.input}
			onkeydown={nameEdit.keydown}
			onblur={nameEdit.blur}
		/>
	{:else}
		<div
			class="relative min-w-0 flex-[0_1_auto]"
			data-placement-attribute={heading ? undefined : attribute.id}
			data-placement-parent={heading ? undefined : ''}
		>
			<div class="min-w-0">
				<button
					bind:this={nameButton}
					type="button"
					class={cn(
						'max-w-full min-w-0 truncate rounded-sm text-left underline decoration-transparent underline-offset-4 hover:decoration-ink-3 focus-visible:decoration-ink max-md:min-h-tap max-md:min-w-tap coarse:min-h-tap',
						heading ? 'text-base leading-6 font-semibold' : 'text-sm font-medium',
						!heading && placement.isDestination(attribute.id, '') && 'bg-hover'
					)}
					aria-label={m.configuration_attribute_rename({ name: displayName })}
					title={`${displayName} — ${attributeType}: ${typeHelp}`}
					onclick={nameEdit.start}
				>
					{displayName}
				</button>
			</div>
			{#if !heading && placement.source && placement.eligible( { attributeId: attribute.id, parentId: '' } )}
				<button
					type="button"
					class="absolute inset-0 z-10 rounded-sm"
					aria-label={m.configuration_placement_root({ name: displayName })}
				></button>
			{/if}
		</div>
	{/if}
{/snippet}

<div
	role="treeitem"
	aria-selected={detail && expanded}
	aria-level="1"
	aria-expanded={expandable ? expanded : undefined}
	aria-label={accessibleName}
	tabindex={focusedId === attribute.id ? 0 : -1}
	data-testid="attribute-row"
	data-attribute-id={attribute.id}
	data-row-id={attribute.id}
	data-level="1"
	class={cn(
		'group/item relative outline-none focus-visible:ring-2 focus-visible:ring-focus focus-visible:ring-inset',
		// List and detail: the item is just its row, one list column wide; the values are
		// placed beside it from the tree's own corner (see the detail block below).
		detail && 'static w-50'
	)}
	class:opacity-40={reordering}
	onfocus={() => onFocusRow(attribute.id)}
>
	<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
	<div
		class={cn(
			'group/row relative grid min-h-10 items-center coarse:min-h-tap',
			detail
				? 'min-h-9 cursor-pointer grid-cols-[1rem_minmax(0,1fr)_auto] gap-1.5 rounded-item px-2.5 coarse:grid-cols-[var(--tap-target)_minmax(0,1fr)_auto]'
				: `${rowColumns} gap-2 px-1`,
			// List and detail: no dropdown arrow; the whole row selects and a soft fill marks the pick.
			detail && (expanded ? 'bg-inset font-semibold' : 'hover:bg-hover'),
			placement.isDestination(attribute.id, '') && outlineRing
		)}
		onclick={selectFromRow}
	>
		{#if dropEdge}
			{@render dropLine(
				`${detail ? 'left-2.5' : 'left-[2.25rem]'} ${dropEdge === 'top' ? '-top-1' : '-bottom-1'}`
			)}
		{/if}
		{#if detail}
			<!-- The row's own select control: a transparent cover, so keyboard and assistive technology still toggle it. -->
			<button
				type="button"
				class="absolute inset-0 z-[1] rounded-item focus-visible:ring-2 focus-visible:ring-focus focus-visible:ring-inset"
				aria-label={m.configuration_attribute_toggle({ name: displayName })}
				aria-expanded={expanded}
				aria-controls={expanded ? `${attribute.id}-answers` : undefined}
				disabled={saving}
				onclick={() => onToggleExpanded(attribute.id)}
			></button>
			{@render reorderHandle(
				'relative z-[2] -mx-1.5 size-6 opacity-0 group-focus-within/row:opacity-100 group-hover/row:opacity-100 coarse:opacity-100'
			)}
			<!-- Above the row's button while a value is placed, so a refusal can say why. -->
			<div
				class={cn('relative min-w-0', placement.source && 'z-[2]')}
				data-placement-attribute={attribute.id}
				data-placement-parent=""
			>
				<span
					class={cn(
						'block truncate text-sm',
						expanded && 'font-semibold',
						placement.isDestination(attribute.id, '') && 'w-fit rounded-sm bg-hover'
					)}
					title={displayName}
				>
					{displayName}
				</span>
				{#if placement.source && placement.eligible({ attributeId: attribute.id, parentId: '' })}
					<button
						type="button"
						class="absolute inset-0 z-10 rounded-sm"
						aria-label={m.configuration_placement_root({ name: displayName })}
					></button>
				{/if}
			</div>
			<OutlineCount
				class={cn(
					'pointer-events-none text-[0.8125rem] text-ink-3 [@media(hover:hover)]:group-focus-within/row:opacity-0 [@media(hover:hover)]:group-hover/row:opacity-0'
				)}
				count={workersAnswering}
			/>
			{@render deleteButton('absolute top-1/2 right-1.5 z-[2] size-7 -translate-y-1/2')}
		{:else}
			{#if isText}
				<span></span>
			{:else}
				<button
					type="button"
					class={outlineDisclosure}
					aria-label={m.configuration_attribute_toggle({ name: displayName })}
					aria-expanded={expanded}
					aria-controls={expanded ? `${attribute.id}-answers` : undefined}
					disabled={saving}
					onpointerdown={(event) => event.stopPropagation()}
					onclick={() => onToggleExpanded(attribute.id)}
				>
					<ChevronDownIcon
						class={`size-4 text-ink-3 transition-transform duration-(--motion-base) ease-out motion-reduce:transition-none ${expanded ? '' : '-rotate-90'}`}
					/>
				</button>
			{/if}

			<div class="flex min-w-0 flex-wrap items-center gap-1">
				{@render reorderHandle('')}
				<div class="flex min-w-0 flex-1 flex-wrap items-center gap-1">
					{@render nameEditor(false)}
					{#if !nameEdit.editing && typeOptions.length === 1}
						<span class="shrink-0 rounded-control bg-inset px-2.5 text-xs leading-6 text-ink-2">
							{attributeType}
						</span>
					{:else if !nameEdit.editing}
						<button
							type="button"
							class="shrink-0 rounded-control bg-inset px-2.5 text-xs leading-6 text-ink-2 hover:bg-hover focus-visible:ring-2 focus-visible:ring-focus max-md:min-h-tap max-md:min-w-tap coarse:min-h-tap"
							aria-label={m.configuration_attribute_type_toggle({
								current: attributeType,
								next: attributeTypeLabel(nextType)
							})}
							aria-pressed={attribute.type === 'tag'}
							title={`${attributeType}: ${typeHelp}`}
							onclick={() => changeType(nextType)}
						>
							{attributeType}
						</button>
					{/if}
					{#if nameEdit.error}
						<div class="basis-full">
							<Field.Error id={`${attribute.id}-name-error`}>{nameEdit.error}</Field.Error>
						</div>
					{/if}
				</div>
			</div>

			<OutlineCount count={workersAnswering} />
			<div class="flex items-center justify-end">
				{@render deleteButton('size-tap md:size-7')}
			</div>
		{/if}
		{#if placement.isDestination(attribute.id, '')}
			{@render dropLine(`-bottom-1 ${detail ? 'left-2.5' : 'left-[2.25rem]'}`)}
		{/if}
	</div>

	{#if expanded && (detail || !isText)}
		<!-- In list and detail, the whole block fills the detail column beside the list. -->
		<div
			transition:fold={{ floating: detail, reduced: reducedMotion() }}
			bind:clientHeight={detailHeight}
			class={cn(
				detail && 'absolute top-1 right-0 left-56 border-s border-rule pl-4 [--abbr-w:6.25rem]'
			)}
			class:opacity-40={reordering}
			data-testid={detail ? 'attribute-detail' : undefined}
		>
			{#if detail}
				<div class="flex min-h-6 items-center gap-2">
					{@render nameEditor(true)}
				</div>
				{#if nameEdit.error}
					<Field.Error id={`${attribute.id}-name-error`}>{nameEdit.error}</Field.Error>
				{/if}
				{#if typeChoices.length === 1}
					<p class="mt-2 text-sm font-semibold">{attributeType}</p>
				{:else}
					<div
						role="group"
						aria-label={m.configuration_attribute_type()}
						class="mt-2 inline-flex gap-0.5 rounded-control border border-rule p-0.5"
					>
						{#each typeChoices as choice (choice.type)}
							{@const on = attribute.type === choice.type}
							<button
								type="button"
								class={cn(
									'min-h-7 rounded-sm px-3 text-[0.8125rem] text-ink-2 hover:bg-hover focus-visible:ring-2 focus-visible:ring-focus max-md:min-h-tap max-md:min-w-tap coarse:min-h-tap',
									on && 'bg-hover font-semibold text-ink'
								)}
								aria-label={on
									? choice.long
									: m.configuration_attribute_type_toggle({
											current: attributeType,
											next: choice.long
										})}
								aria-pressed={on}
								title={on ? `${choice.long}: ${choice.help}` : `${attributeType}: ${typeHelp}`}
								disabled={saving}
								onclick={() => {
									if (!on) changeType(choice.type);
								}}
							>
								{choice.short}
							</button>
						{/each}
					</div>
				{/if}
			{/if}
			{#if isText}
				<p id={`${attribute.id}-answers`} class="mt-2 text-sm text-ink-3">{typeHelp}</p>
			{:else if detail}
				<div
					aria-hidden="true"
					class="mt-4 grid grid-cols-[1.5rem_minmax(0,1fr)_var(--abbr-w)_var(--worker-count-w)_var(--row-actions-w)] items-center gap-1 border-b border-rule pb-1"
				>
					<span></span>
					<span class="key min-w-0 truncate">{m.configuration_values_heading()}</span>
					<span
						class="key min-w-0 text-center leading-tight wrap-anywhere hyphens-auto"
						data-testid="abbreviation-header"
					>
						{m.configuration_column_abbreviation()}
					</span>
					<span
						class="key min-w-0 text-right leading-tight wrap-anywhere hyphens-auto"
						data-testid="worker-count-header"
					>
						{m.configuration_column_workers()}
					</span>
					<span></span>
				</div>
			{/if}
			{#if !isText}
				<!-- One guide line for the root answers' level (a tree only; the detail is a ruled table). -->
				<div
					id={`${attribute.id}-answers`}
					role="group"
					data-testid="attribute-answers"
					class={cn(!detail && outlineRail)}
				>
					{#each roots as answer (answer.id)}
						<AnswerOutline
							{answer}
							{placement}
							attributeId={attribute.id}
							attributeType={attribute.type}
							depth={2}
							allAnswers={answers}
							{expandedIds}
							{counts}
							disabled={saving}
							{focusedId}
							actions={answerActions}
							{onToggleExpanded}
							{onFocusRow}
							{detail}
						/>
					{/each}
					{#if !roots.length}
						<p class="px-2 py-1.5 text-sm text-ink-3">{m.configuration_no_answers()}</p>
					{/if}
				</div>
			{/if}
			{#if placement.destination?.attributeId === attribute.id}
				<div
					class="sticky bottom-0 z-20 grid min-w-0 gap-0.5 rounded-control border border-rule-strong bg-panel p-2 text-xs leading-4 text-ink-2 shadow-sm {detail
						? ''
						: 'ml-4'}"
					data-testid="placement-preview"
				>
					<span class="truncate font-medium" title={placement.destinationLabel}>
						{placement.destinationLabel}
					</span>
					<span class="min-w-0 pl-2 break-words">
						{m.configuration_placement_preview({ name: placement.sourceLeafLabel })}
					</span>
				</div>
			{/if}
			{#if attribute.moveError}
				<div class={detail ? '' : 'ml-4 pl-2'}>
					<Field.Error>{attribute.moveError}</Field.Error>
				</div>
			{/if}
			{#if attribute.removalError}
				<div class={detail ? '' : 'ml-4 pl-2'}>
					<Field.Error>{attribute.removalError}</Field.Error>
				</div>
			{/if}
			{#if !isText}
				<AttributeTools
					{attribute}
					{saving}
					{onAddOption}
					onCreated={(id) => void enterCreatedAnswer(id, { kind: 'root' })}
					{placement}
					{detail}
				/>
			{/if}
		</div>
	{/if}
	{#if !expanded && placement.destination?.attributeId === attribute.id}
		<div
			class={cn(
				'sticky bottom-0 z-20 ml-4 grid min-w-0 gap-0.5 bg-panel py-1 pl-2 text-xs leading-4 text-ink-2',
				detail && 'w-50'
			)}
			data-testid="placement-preview"
		>
			<span class="truncate font-medium" title={placement.destinationLabel}>
				{placement.destinationLabel}
			</span>
			<span class="min-w-0 pl-2 break-words">
				{m.configuration_placement_preview({ name: placement.sourceLeafLabel })}
			</span>
		</div>
	{/if}
</div>
