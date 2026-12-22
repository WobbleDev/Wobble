<script lang="ts">
	import { confirmChange } from '#lib/shared/ui/confirm-change.ts';
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { cn } from '#lib/utils.ts';
	import { createDataTableActionState } from '../bulk-actions/action-state.svelte.ts';
	import type { DataTableEditReport } from '../features.ts';
	import { runSingleEdit } from '../bulk-actions/bulk-actions.ts';
	import type { OptionChoice } from '../../answers.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { formatList } from '#lib/i18n/format.ts';

	type BaseProps = {
		/** Optional worker ID so post-refresh highlights and Undo returns target this row. */
		workerId?: string;
		workerName: string;
		showChevron?: boolean;
		label: string;
		/** The lower-case action name: "assessment", "languages", or an Attribute's own label. */
		actionLabel?: string;
		/** What the menu offers: `value` is what a choice saves, `label` what it shows. */
		options: readonly OptionChoice[];
		/** Colour for the selected value's leading dot (Assessment). */
		swatch?: string;
		/** Colour per option, used for the dots inside the menu. */
		swatchFor?: (value: string) => string;
		/** The no-value reading for this Attribute's cell; an em dash when not given. */
		emptyLabel?: string;
		/** The reading's secondary description, when a real answer reads the same. */
		emptyDescription?: string;
		/** Called once the write landed, with its reload and Undo outcome. */
		onSaved?: (report: DataTableEditReport) => void;
		/** Called with a plain-words message when the write did not save. */
		onFailed?: (message: string) => void;
		fallbackMessage?: string;
	};

	/** The cell runs the edit itself, from a write and a refresh. */
	type WriteProps<T> = {
		/**
		 * Saves the choice. It may answer its own way back (an edit that restores a
		 * stored snapshot); without one, Undo re-saves the previous value.
		 */
		onUpdate: (value: T) => Promise<void | (() => Promise<void>)>;
		/** Kept apart from `onUpdate` so a reload failure is not a write failure. */
		refresh: () => Promise<void>;
		onEdit?: undefined;
	};
	/** The edit runs elsewhere and answers its report. */
	type EditProps = {
		onEdit: (value: string) => Promise<DataTableEditReport>;
		onUpdate?: undefined;
		refresh?: undefined;
	};

	type SingleProps = BaseProps & {
		type: 'single';
		selected: string | '';
		allowNone?: boolean;
		showBadge?: boolean;
		invalidMessage?: string;
	} & (WriteProps<string> | EditProps);

	type MultiProps = BaseProps & {
		type: 'multi';
		selected: readonly string[];
	} & WriteProps<string[]>;

	let props: SingleProps | MultiProps = $props();

	const updateState = createDataTableActionState();
	let triggerNode = $state<HTMLElement | null>(null);
	let armed = $state(false);
	// The menu opens with the cell's first use and closes once its save lands: a
	// multi menu stays open across toggles (closeOnSelect is off), but an open
	// menu holds the body's pointer events, so one left open after the write
	// reads as the whole app freezing in place.
	let menuOpen = $state(false);
	function arm() {
		armed = true;
		menuOpen = true;
	}

	const actionLabel = $derived(props.actionLabel ?? props.label);
	// The generic field copy, because this cell now serves every Attribute.
	const fallbackMessage = $derived(
		props.fallbackMessage ?? m.workers_field_save_fallback({ field: actionLabel })
	);

	const invalidMessage = $derived(
		props.type === 'single'
			? (props.invalidMessage ?? m.workers_field_save_fallback({ field: actionLabel }))
			: ''
	);

	const savedMessage = $derived(
		m.workers_field_saved({ worker: props.workerName, field: props.label })
	);

	/** The text a value shows as; blank when the menu does not offer it. */
	function labelOf(value: string): string {
		return props.options.find((candidate) => candidate.value === value)?.label ?? '';
	}

	/** Runs one edit, then confirms it here and hands its report on. */
	async function run(edit: () => Promise<DataTableEditReport>) {
		if (updateState.pending) return;

		let report: DataTableEditReport | null = null;
		const saved = await updateState.run(async () => {
			const result = await edit();
			// Only a write failure is the cell's own error; a failed reload is reported.
			if (result.error) throw new Error(result.error);
			report = result;
		}, fallbackMessage);
		if (saved && report) {
			if (!(report as DataTableEditReport).refreshError) confirmChange(triggerNode);
			props.onSaved?.(report);
			// The write landed: hand the page back. A failed write keeps the menu
			// open so the choice can be tried again.
			menuOpen = false;
		}
		// The cell keeps its previous value; the status line says why.
		else if (!saved) props.onFailed?.(fallbackMessage);
	}

	function commit(
		apply: () => Promise<void>,
		restore: () => Promise<void>,
		refresh: () => Promise<void>
	) {
		return run(() =>
			runSingleEdit({
				workerId: props.workerId,
				apply,
				restore,
				refresh,
				summary: savedMessage,
				fallback: fallbackMessage
			})
		);
	}

	async function updateSingle(value: string) {
		if (props.type !== 'single' || updateState.pending) return;

		const option =
			value === '' ? '' : props.options.find((candidate) => candidate.value === value)?.value;
		if (option === undefined) {
			props.onFailed?.(invalidMessage);
			return;
		}

		if (props.onEdit) {
			const edit = props.onEdit;
			await run(() => edit(option));
			return;
		}

		// Snapshot the write: Undo must reach the Worker this edit started on (ticket 25).
		const update = props.onUpdate;
		const previous = props.selected;

		let undo: (() => Promise<void>) | undefined;
		await commit(
			async () => {
				const way = await update(option);
				if (typeof way === 'function') undo = way;
			},
			() => (undo ? undo() : update(previous).then(() => undefined)),
			props.refresh
		);
	}

	async function updateMulti(option: string, checked: boolean) {
		if (props.type !== 'multi' || updateState.pending) return;

		const previous = [...props.selected];
		const update = props.onUpdate;
		const values = checked
			? [...props.selected, option]
			: props.selected.filter((value) => value !== option);

		await commit(
			() => update(values).then(() => undefined),
			() => update(previous).then(() => undefined),
			props.refresh
		);
	}
</script>

{#snippet swatchDot(value: string)}
	{#if props.swatchFor}
		<SwatchDot color={props.swatchFor(value)} />
	{/if}
{/snippet}

{#snippet emptyValue()}
	<!-- The long "No …" reading stops at two lines: unclamped it wraps a word or less per
	     line in a phone-width column and makes every row several times taller. -->
	<span
		class="line-clamp-2 min-w-0 break-words whitespace-normal text-ink-3"
		title={props.emptyDescription
			? `${props.emptyLabel ?? '—'} · ${props.emptyDescription}`
			: (props.emptyLabel ?? '—')}
		data-cell-text
		data-cell-empty
	>
		{props.emptyLabel ?? '—'}{#if props.emptyDescription}<span class="ml-1 text-xs"
				>· {props.emptyDescription}</span
			>{/if}
	</span>
{/snippet}

{#snippet triggerButton(extra: Record<string, unknown>)}
	<Button
		{...extra}
		bind:ref={triggerNode}
		variant="ghost"
		class={cn(
			// Extend into both negative margins to keep the full text width while
			// preserving display padding, font, line height, alignment and row height.
			'focus-visible:outline-focus -mx-1 h-auto min-h-tap w-[calc(100%+0.5rem)] min-w-0 justify-start gap-1.5 rounded-none px-1 text-left font-normal transition-[background-color] duration-(--motion-immediate) ease-out outline-none focus-visible:outline-2 focus-visible:-outline-offset-2 aria-expanded:bg-inset motion-reduce:transition-none lg:min-h-7',
			updateState.pending && 'cursor-progress'
		)}
		aria-label={props.type === 'multi' && props.selected.length > 0
			? m.workers_cell_edit_selected({
					field: actionLabel,
					worker: props.workerName,
					values: formatList(props.selected.map(labelOf))
				})
			: m.workers_cell_edit({ field: actionLabel, worker: props.workerName })}
		aria-busy={updateState.pending}
		disabled={updateState.pending}
	>
		{#if props.type === 'single'}
			{#if props.selected}
				{#if props.swatch}
					<span class="flex min-w-0 items-start gap-1.5">
						<SwatchDot color={props.swatch} class="mt-1.5" />
						<!-- No `min-w-0`: an Assessment word stays whole, using the cell padding if it
						     must, rather than breaking mid-word. -->
						<span
							class="break-words whitespace-normal"
							title={labelOf(props.selected)}
							data-cell-text>{labelOf(props.selected)}</span
						>
						{#if props.showChevron}<ChevronDownIcon class="mt-0.5 size-3.5 text-ink-3" />{/if}
					</span>
				{:else if props.showBadge}
					<span
						class="min-w-0 rounded-item bg-inset px-1.5 py-0.5 break-words whitespace-normal"
						title={labelOf(props.selected)}
						data-cell-text
					>
						{labelOf(props.selected)}
					</span>
				{:else}
					<span
						class="min-w-0 break-words whitespace-normal"
						title={labelOf(props.selected)}
						data-cell-text>{labelOf(props.selected)}</span
					>
				{/if}
			{:else}
				{@render emptyValue()}
			{/if}
		{:else if props.selected.length > 0}
			<span class="flex min-w-0 flex-nowrap items-center gap-1 overflow-hidden" data-cell-multi>
				{#each props.selected.slice(0, 2) as value (value)}
					<span
						title={labelOf(value)}
						class="h-5 min-w-0 truncate rounded-item bg-inset px-1.5 text-sm leading-5 whitespace-nowrap"
						data-cell-text>{labelOf(value)}</span
					>
				{/each}
				{#if props.selected.length > 2}
					<span
						class="h-5 shrink-0 rounded-item bg-inset px-1.5 text-sm leading-5 whitespace-nowrap text-ink-3"
						data-cell-text>+{props.selected.length - 2}</span
					>
				{/if}
			</span>
		{:else}
			{@render emptyValue()}
		{/if}
	</Button>
{/snippet}

{#if !armed}
	<!--
		Until it is first used a cell is only its trigger: a menu root per cell, a dozen
		per row, made scrolling mount rows too slowly. The first click, or the key that
		opens an editor, mounts the real menu already open.
	-->
	{@render triggerButton({
		'aria-haspopup': 'menu',
		'aria-expanded': false,
		onclick: arm,
		onkeydown: (event: KeyboardEvent) => {
			if (event.key === 'Enter' || event.key === ' ' || event.key === 'ArrowDown') {
				event.preventDefault();
				event.stopPropagation();
				arm();
			}
		}
	})}
{:else}
	<DropdownMenu.Root bind:open={menuOpen}>
		<DropdownMenu.Trigger>
			{#snippet child({ props: triggerProps })}
				{@render triggerButton(triggerProps)}
			{/snippet}
		</DropdownMenu.Trigger>
		<DropdownMenu.Content
			align="start"
			onCloseAutoFocus={(event) => {
				// Opened from the grid, the editor hands focus back to its cell, not the
				// control inside it, which is out of the Tab order there.
				const cell = triggerNode?.closest<HTMLElement>('td[data-column-id][tabindex]');
				if (!cell) return;
				event.preventDefault();
				cell.focus();
			}}
		>
			{#if props.options.length === 0}
				<!--
				An unconfigured category opens an empty box otherwise: the trigger is
				still an editor, but the Worksite has not said what the values are.
				The Workers table is not where that list is written, so point at the view
				that owns it rather than leaving the menu blank.
			-->
				<div class="grid gap-0.5 px-2 py-1.5">
					<p class="text-sm text-muted-foreground">{m.workers_filter_nothing_set_up()}</p>
					<p class="text-sm text-muted-foreground">
						{m.workers_filter_add_in_configuration({ label: props.label })}
					</p>
				</div>
			{:else if props.type === 'single'}
				<DropdownMenu.RadioGroup
					value={props.selected}
					onValueChange={(value) => updateSingle(value)}
				>
					{#if props.allowNone}
						<DropdownMenu.RadioItem value="" disabled={updateState.pending}>
							{m.common_none()}
						</DropdownMenu.RadioItem>
					{/if}
					{#each props.options as option (option.value)}
						<DropdownMenu.RadioItem value={option.value} disabled={updateState.pending}>
							<span class="flex items-center gap-2">
								{@render swatchDot(option.value)}
								{option.label}
							</span>
						</DropdownMenu.RadioItem>
					{/each}
				</DropdownMenu.RadioGroup>
			{:else}
				{#each props.options as option (option.value)}
					<DropdownMenu.CheckboxItem
						checked={props.selected.includes(option.value)}
						onCheckedChange={(checked) => updateMulti(option.value, checked === true)}
						closeOnSelect={false}
						disabled={updateState.pending}
					>
						{option.label}
					</DropdownMenu.CheckboxItem>
				{/each}
			{/if}
		</DropdownMenu.Content>
	</DropdownMenu.Root>
{/if}
