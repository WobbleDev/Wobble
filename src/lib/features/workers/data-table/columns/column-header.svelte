<script lang="ts">
	import { cn } from '#lib/utils.ts';
	import type { Column } from '@tanstack/svelte-table';
	import type { DataTableFeatures } from '../features.ts';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import ArrowUpIcon from '@lucide/svelte/icons/arrow-up';
	import ArrowUpDownIcon from '@lucide/svelte/icons/arrow-up-down';
	import FunnelIcon from '@lucide/svelte/icons/funnel';
	import DataTableChoiceFilterDropdown from '../filters/choice-filter-dropdown.svelte';
	import type { OptionChoice } from '../../answers.ts';
	import { m } from '#lib/paraglide/messages.js';
	import {
		NO_SELECTION_CHOICE,
		readAnswerFilter,
		toggleAnswerFilter
	} from '#lib/shared/workers/worker-filters.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';

	let {
		column,
		title,
		filter
	}: {
		// eslint-disable-next-line @typescript-eslint/no-explicit-any -- This shared header accepts columns with different value types (strings, literal unions, etc.).
		column: Column<DataTableFeatures, Worker, any>;
		title: string;
		/** When set, the header offers a filter menu over these options. */
		filter?: {
			options: readonly OptionChoice[];
			assessment?: boolean;
			answers?: boolean;
		};
	} = $props();

	const selected = $derived.by(() => {
		const value = column.getFilterValue();
		if (filter?.answers) {
			const answerFilter = readAnswerFilter(value);
			return answerFilter.missing
				? [...answerFilter.answers, NO_SELECTION_CHOICE]
				: answerFilter.answers;
		}
		return Array.isArray(value)
			? value.filter((option): option is string => typeof option === 'string')
			: [];
	});

	/** Workers per option value, over the whole Workers table rather than the filtered rows. */
	const optionCounts: Record<string, number> = $derived.by(() => {
		const counts: Record<string, number> = {};
		for (const row of column.table.getCoreRowModel().rows) {
			const value = row.getValue(column.id);
			for (const option of Array.isArray(value) ? value : [value]) {
				if (typeof option === 'string') counts[option] = (counts[option] ?? 0) + 1;
			}
		}
		return counts;
	});

	let headingNode = $state<HTMLElement | null>(null);
	let lastSortIdentity: string | null = null;
	let sortWash: Animation | null = null;
	let userInitiatedSort = false;

	const currentSort = $derived(column.getIsSorted());
	const sortIdentity = $derived(currentSort ? `${column.id}:${currentSort}` : `${column.id}:none`);

	function washHeading() {
		const target = headingNode?.closest('th') ?? headingNode;
		if (!target?.isConnected || reducedMotion()) return;
		sortWash?.cancel();
		const baseBg = getComputedStyle(target).backgroundColor;
		sortWash = target.animate(
			[
				{ backgroundColor: `color-mix(in oklab, var(--action) 12%, ${baseBg})` },
				{ backgroundColor: baseBg }
			],
			{ id: 'sort-changed', duration: MOTION_MS.slow, easing: 'ease-out' }
		);
	}

	$effect(() => {
		const identity = sortIdentity;
		if (lastSortIdentity === null) {
			lastSortIdentity = identity;
			return;
		}
		if (identity !== lastSortIdentity) {
			lastSortIdentity = identity;
			if (userInitiatedSort) {
				userInitiatedSort = false;
				washHeading();
			}
		} else {
			userInitiatedSort = false;
		}
		return () => {
			// Leave an active wash intact across non-sort updates.
		};
	});

	const baseToggleSort = $derived(column.getToggleSortingHandler());
	function onToggleSort(event: MouseEvent) {
		userInitiatedSort = true;
		baseToggleSort?.(event);
	}

	function toggleOption(value: string, checked: boolean) {
		if (filter?.answers) {
			column.setFilterValue(toggleAnswerFilter(column.getFilterValue(), value, checked));
			return;
		}

		const next = checked
			? [...new Set([...selected, value])]
			: selected.filter((chosen) => chosen !== value);

		column.setFilterValue(next.length ? next : undefined);
	}
</script>

{#snippet filterMenu()}
	{#if filter}
		<DataTableChoiceFilterDropdown
			label={title}
			options={filter.options}
			{selected}
			onToggle={toggleOption}
			counts={() => optionCounts}
			assessment={filter.assessment}
		>
			{#snippet trigger({ props })}
				<Button
					{...props}
					variant="ghost"
					size="icon"
					aria-label={selected.length > 0
						? `${m.workers_filter_aria({ title })} (${selected.length})`
						: m.workers_filter_aria({ title })}
					class={`relative size-7 min-h-tap min-w-tap p-0 hover:bg-ink/10 aria-expanded:bg-ink/10 lg:min-h-7 lg:min-w-7 ${selected.length ? 'text-action' : 'text-ink-3'}`}
				>
					<FunnelIcon class="size-3" />
					{#if selected.length}
						<span class="absolute top-1 right-1 size-1.5 rounded-full bg-action"></span>
					{/if}
				</Button>
			{/snippet}
		</DataTableChoiceFilterDropdown>
	{/if}
{/snippet}

{#if column.getCanSort()}
	<!-- The label voice, declared here rather than inherited: the button's own
	     size, weight and (from the user agent) case would otherwise win over the
	     header cell's, and a sortable header would not match a fixed one. A
	     sortable header is a column label, so it takes the label role's size and
	     tracking, not the smaller key step a button tends to reach for. -->
	<span
		bind:this={headingNode}
		class="column-heading inline-flex max-w-full min-w-0 items-center gap-0.5 lg:relative lg:flex lg:justify-between"
	>
		<Button
			variant="ghost"
			class="-mx-1.5 h-7 min-h-tap min-w-tap shrink gap-1 px-1.5 font-mono text-xs font-medium tracking-key uppercase lg:min-h-7 lg:min-w-0"
			onclick={onToggleSort}
		>
			<span class="column-title min-w-0 truncate" class:text-ink={!!column.getIsSorted()} {title}>
				{title}
			</span>
			{#if column.getIsSorted()}
				<ArrowUpIcon
					class={cn(
						'size-3 text-ink transition-transform',
						column.getIsSorted() === 'desc' && 'rotate-180'
					)}
					data-icon="inline-end"
				/>
			{:else}
				<ArrowUpDownIcon class="size-3 text-ink-3" data-icon="inline-end" />
			{/if}
		</Button>
		{#if filter}
			{@render filterMenu()}
		{/if}
	</span>
{:else if filter}
	<span class="inline-flex items-center gap-1">
		{title}
		{@render filterMenu()}
	</span>
{:else}
	{title}
{/if}

<style>
	/* Keep the trailing filter visually inside its column, including where
       the next heading is closer than the current column's label. */
	:global([role='grid'] th[data-workers-mobile-width]:not(:last-child)) .column-heading::after {
		content: '';
		position: absolute;
		inset-inline-end: -0.5rem;
		top: 50%;
		height: 1.25rem;
		transform: translateY(-50%);
		border-inline-end: 1px solid var(--rule);
		pointer-events: none;
	}

	/* On a shrinking desktop grid the title stays part of the sort button.
       Its full line sits above two separate targets, leaving room for the label
       without stealing any of the filter's hit area. */
	:global([data-stack-headings]) .column-heading {
		position: relative;
		justify-content: flex-start;
		margin-block: 0.375rem;
		padding-top: 1.125rem;
		gap: 0.25rem;
	}

	:global([data-stack-headings]) .column-heading :global(button) {
		width: max(1.5rem, 24px);
		min-width: max(1.5rem, 24px);
		height: max(1.5rem, 24px);
		min-height: max(1.5rem, 24px);
		padding-inline: 0;
	}

	:global([data-stack-headings]) .column-heading :global(button:first-child) {
		position: static;
		margin-inline: -0.375rem 0;
		translate: none;
		transform: none;
	}

	:global([data-stack-headings]) .column-title {
		position: absolute;
		inset: 0 0 auto;
		text-align: left;
	}

	:global([data-stack-headings])
		.column-heading
		:global(button:is(:hover, :focus-visible) .column-title) {
		text-decoration: underline;
		text-underline-offset: 0.125rem;
	}
</style>
