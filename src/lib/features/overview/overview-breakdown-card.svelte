<script lang="ts">
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import * as Select from '#lib/components/ui/select/index.ts';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { assessmentGroupLabel, assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import GroupPager from './group-pager.svelte';
	import { pct, type DashboardTheme } from './overview-dashboard-presentation.ts';
	import {
		groupIdentityKey,
		type createOverviewBreakdownCard
	} from './overview-breakdown-card.svelte.ts';
	import type { createOverviewGrouping } from './overview-grouping.svelte.ts';
	import CoverageMarks from './coverage-marks.svelte';
	import OverviewSegmentBar from './overview-segment-bar.svelte';
	import { groupHref, segmentHref } from './summary-links.ts';
	import { groupRowKey, type GroupReading } from './support-summary.ts';

	let {
		grouping,
		activeGroup,
		categories,
		groups,
		card,
		theme,
		palette,
		reducedMotion = false,
		focused = false
	}: {
		activeGroup?: string;
		grouping: ReturnType<typeof createOverviewGrouping<WorkerAttributeDefinition>>;
		categories: readonly WorkerAttributeDefinition[];
		groups: GroupReading[];
		card: ReturnType<typeof createOverviewBreakdownCard>;
		theme: DashboardTheme;
		palette: 'default' | 'colorblind';
		reducedMotion?: boolean;
		focused?: boolean;
	} = $props();

	const attribute = $derived(grouping.attribute);
	const breakdownPaging = $derived(card.paging);
	// A column for the chevrons only while some row can open, so names stay aligned.
	const hasBranches = $derived(groups.some((group) => group.expandable || group.expanded));
	const pageHasCoverage = $derived(
		card.visibleRows.some((index) => {
			const g = groups[index];
			return g !== undefined && (g.leaders > 0 || g.needed > 0);
		})
	);
	let breakdownBody: HTMLElement | undefined = $state();
	let breakdownList: HTMLElement | undefined = $state();
	let breakdownFooter: HTMLElement | undefined = $state();
	$effect(() => card.syncGrouping());
	$effect(() => card.observe(breakdownBody, breakdownFooter));
	$effect(() => {
		if (focused || reducedMotion) {
			card.resetAnimations();
		}
	});
	$effect(() => {
		void card.groupingKey;
		void groups;
		void breakdownPaging.page;
		card.animate(breakdownList, reducedMotion);
	});
	$effect.pre(() => {
		void card.groupingKey;
		void groups;
		card.snapshot(breakdownList);
	});
</script>

<!-- Breakdown by attribute -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<section
	class="panel flex min-h-0 flex-col"
	aria-label="{m.overview_dashboard_by()} {attribute?.name ?? ''}"
	onkeydown={card.paging.handleKeydown}
	data-breakdown-ready={card.paging.ready}
>
	<div class="dashboard-card-header breakdown-header shrink-0">
		<h2 class="section-title min-w-0 truncate">{m.overview_dashboard_by()}</h2>
		{#if attribute}
			<Select.Root type="single" bind:value={grouping.groupBy} onValueChange={grouping.change}>
				<Select.Trigger
					size="sm"
					aria-label={attribute.name}
					class="breakdown-selector h-auto min-h-tap min-w-tap justify-self-end border border-rule-strong bg-panel px-2 py-0 text-[0.8125rem] font-medium !text-ink shadow-none lg:min-h-7 lg:min-w-0 [&_*]:!text-ink [@media(pointer:coarse)]:min-h-tap [@media(pointer:coarse)]:min-w-tap"
				>
					{attribute?.name}
				</Select.Trigger>
				<Select.Content>
					{#each categories as option (option.id)}
						<Select.Item value={option.id}>{option.name}</Select.Item>
					{/each}
				</Select.Content>
			</Select.Root>
		{/if}
	</div>
	<div class="breakdown-pages relative flex min-h-0 flex-1 flex-col" bind:this={breakdownBody}>
		<ul
			bind:this={breakdownList}
			class="relative min-h-0 flex-1 overflow-hidden border-t border-ink"
			class:border-b={!card.showFooter}
			class:empty-breakdown={!attribute || groups.length === 0}
			data-breakdown-rows
			style:--group-count={Math.max(1, groups.length)}
		>
			{#if !attribute}
				<li class="text-sm text-ink-3">{m.overview_no_grouping_message()}</li>
			{:else if groups.length === 0}
				<li class="text-sm text-ink-3">
					{m.overview_no_values({ attribute: attribute.name })}
				</li>
			{/if}
			{#each groups as group, index (groupRowKey(group))}
				{@const offPage = breakdownPaging.ready && !card.visibleRows.includes(index)}
				{@const hasMarks = group.leaders > 0 || group.needed > 0}
				{@const descId = `group-cov-${groupRowKey(group)}`}
				<li
					class="breakdown-row flex min-h-[5.5rem] flex-col justify-center border-t border-rule"
					class:off-page={offPage}
					inert={offPage}
					aria-hidden={offPage ? 'true' : undefined}
					data-reading-id={group.answerId}
					data-group-identity={groupIdentityKey(group)}
					class:reading-active={activeGroup === group.answerId}
					data-group-row
				>
					<div data-group-content class="flex min-w-0 flex-col justify-center">
						<div class="flex items-baseline gap-2">
							{#if group.expandable || group.expanded}
								<button
									type="button"
									class="-my-1 -ml-1 flex size-6 shrink-0 translate-y-1 items-center justify-center rounded-sm text-ink-2 hover:bg-hover hover:text-ink focus-visible:ring-2 focus-visible:ring-focus focus-visible:outline-none max-md:size-tap coarse:size-tap"
									aria-expanded={group.expanded ? 'true' : 'false'}
									aria-label={group.expanded
										? m.mapping_collapse_branch({ answer: group.value })
										: m.mapping_expand_branch({ answer: group.value })}
									data-expand-group={group.answerId}
									onclick={() => {
										card.snapshot(breakdownList);
										grouping.toggleExpanded(group.answerId);
									}}
								>
									<ChevronDownIcon
										class="size-4 transition-transform {group.expanded ? '' : '-rotate-90'}"
									/>
								</button>
							{:else if hasBranches}
								<span class="-ml-1 size-6 shrink-0" aria-hidden="true"></span>
							{/if}
							<div
								class="grid min-w-0 flex-1 grid-cols-[minmax(0,1fr)_auto_auto] items-baseline gap-2"
							>
								<a
									href={groupHref(group)}
									aria-describedby={group.needed > 0 ? descId : undefined}
									class="min-w-0 truncate text-base font-medium text-inherit hover:underline focus-visible:ring-2 focus-visible:ring-focus focus-visible:outline-none"
									title={group.value}
								>
									{group.value}
								</a>
								<span class="font-mono text-xs text-ink-3 tabular-nums">{group.total}</span>
								<span class="text-xl leading-none font-semibold tracking-headline tabular-nums">
									{pct(group.rate)}
								</span>
							</div>
						</div>
						{#if group.needed > 0}
							<span id={descId} class="sr-only">
								{m.overview_group_coverage_inline({
									group: group.value,
									leaders: group.leaders,
									needed: group.needed
								})}
							</span>
						{/if}
						<div class="mt-1.5 {hasBranches ? 'pl-7' : ''}">
							<OverviewSegmentBar
								counts={group.counts}
								height="h-4 text-2xs"
								labelled
								neutral
								hrefFor={(option) => segmentHref(group, option)}
								linkLabel={(option, count) =>
									m.overview_segment_link_group({
										count,
										standing: count === 1 ? assessmentLabel(option) : assessmentGroupLabel(option),
										group: group.value
									})}
								{theme}
								{palette}
							/>
						</div>
						{#if pageHasCoverage}
							<div class="mt-1 min-h-4 {hasBranches ? 'pl-7' : ''}">
								{#if hasMarks}
									<CoverageMarks
										leaders={group.leaders}
										needed={group.needed}
										size="size-2.5"
										cap={20}
										label={m.overview_group_coverage({
											leaders: group.leaders,
											needed: group.needed,
											group: group.value
										})}
										tooltip={m.overview_coverage_tooltip({
											leaders: group.leaders,
											needed: group.needed
										})}
									/>
								{/if}
							</div>
						{/if}
					</div>
				</li>
			{/each}
		</ul>
		<GroupPager
			{...card.range}
			page={breakdownPaging.page}
			pageCount={breakdownPaging.pages.length}
			previousLabel={m.overview_breakdown_previous_label()}
			nextLabel={m.overview_breakdown_next_label()}
			pageLabel={m.overview_breakdown_page_label()}
			onprevious={(button) => breakdownPaging.goTo(breakdownPaging.page - 1, button)}
			onnext={(button) => breakdownPaging.goTo(breakdownPaging.page + 1, button)}
			visible={card.showFooter}
			bind:element={breakdownFooter}
		/>
	</div>
</section>

<style>
	.breakdown-row {
		transition: background-color var(--motion-fast) var(--ease-out);
	}
	/* Size retained rows from the same list, including those off page. Keep the
	   5.5rem minimum used for paging and spend only spare height on leading. */
	@media (width >= 64rem) and (height >= 40rem) {
		[data-breakdown-rows]:not(.empty-breakdown) {
			container-type: size;
		}
		.breakdown-row {
			min-height: clamp(5.5rem, 100cqh / var(--group-count), 7.25rem);
		}
	}
	.breakdown-row.reading-active {
		background-color: color-mix(in oklab, var(--hover) 55%, transparent);
	}
	@container (width < 14rem) {
		.breakdown-header :global(.breakdown-selector) {
			grid-column: 1 / -1;
			justify-self: start;
		}
	}
	.empty-breakdown {
		min-height: min-content;
		flex: none;
	}
	.breakdown-row.off-page {
		position: absolute;
		inset-inline: 0;
		top: 0;
		visibility: hidden;
	}
	/* Below the fixed dashboard floor, keep the reading's page budget bounded. */
	@media (width < 64rem), (height < 40rem) {
		.breakdown-pages {
			/* Reserve a footer and as many rows as this reading needs, up to
			   the normal page limit. Keep the adjacent matrix in the same row. */
			height: min(24rem, calc(var(--reading-height) - 4rem));
			flex: none;
		}
	}
	:global(.dashboard[data-scroll-region]) .breakdown-pages {
		height: 24rem;
		flex: none;
	}
</style>
