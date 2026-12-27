<script lang="ts">
	/**
	 * Overview: four readings laid over the Assessment bullseye floor.
	 *
	 * Overall support and Committee coverage read the whole Worksite; By
	 * Attribute bands and the Agitations matrix read the Attribute named by the
	 * by parameter (Department, then the first Single-Select Attribute, when it
	 * is missing or unknown). The shell owns the bullseye chart backdrop behind this
	 * page; where it cannot be dragged, the fitted chart is drawn in the page
	 * instead. The shell branches this route needs (the rail-reach clip and the
	 * surface-less card) live in the layout, keyed on this route.
	 */
	import { choiceAttributes } from '#lib/domain-vocabulary.ts';
	import { page } from '$app/state';
	import AssessmentBullseye from '#lib/features/overview/bullseye/assessment-bullseye.svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { bullseyeView } from '#lib/features/overview/bullseye/bullseye-view.ts';
	import {
		agitationGroupMatrix,
		assessmentCounts,
		coverageReading,
		groupReadings,
		groupRowKey,
		supportReading
	} from '#lib/features/overview/support-summary.ts';
	import { getLocale } from '#lib/paraglide/runtime.js';
	import { overviewEntranceGuard } from '#lib/features/overview/overview-entrance-guard.svelte.ts';
	import { overviewEntranceAnimationController } from '#lib/features/overview/overview-entrance-animation.svelte.ts';
	import OverviewAgitationsCard from '#lib/features/overview/overview-agitations-card.svelte';
	import { createOverviewAgitationsCard } from '#lib/features/overview/overview-agitations-card.svelte.ts';
	import OverviewBreakdownCard from '#lib/features/overview/overview-breakdown-card.svelte';
	import { createOverviewBreakdownCard } from '#lib/features/overview/overview-breakdown-card.svelte.ts';
	import { overviewFocus } from '#lib/features/overview/overview-focus.svelte.ts';
	import { createOverviewGrouping } from '#lib/features/overview/overview-grouping.svelte.ts';
	import { overviewRootState } from '#lib/features/overview/overview-root-state.svelte.ts';
	import OverviewSupportCard from '#lib/features/overview/overview-support-card.svelte';
	import { NO_SCROLL_FLOOR } from '#lib/features/overview/overview-chart-zoom.ts';
	import { wireOverviewChartZoom } from '#lib/features/overview/overview-chart-zoom.svelte.ts';
	import WorksiteSetupDialog from '#lib/features/overview/worksite-setup-dialog.svelte';
	import { PanCapability } from '#lib/hooks/pan-capability.svelte.ts';
	import { replaceCurrentUrl } from '#lib/shared/app/navigation.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	let pointerGroup = $state<string>();
	let focusGroup = $state<string>();
	function groupAt(target: EventTarget | null) {
		return target instanceof Element
			? target.closest<HTMLElement>('[data-reading-id]')?.dataset.readingId
			: undefined;
	}
	const activeGroup = $derived(focusGroup ?? pointerGroup);

	// The entrance guard stays with the page, as before: the shell-owned chart backdrop
	// animates from it, and the dashboard's own entrance runs from the same claim.
	const entranceAnimation = overviewEntranceAnimationController();
	const panCapability = new PanCapability();
	const claim = overviewEntranceGuard({
		entranceAnimation,
		worksiteId: () => data.worksite?.id,
		reducedMotion: () => panCapability.reducedMotion
	});
	/* Enlarged text, the applied theme and the Assessment palette, read from the
	   document root the first paint writes. */
	const rootState = overviewRootState();

	const workers = $derived(data.workers);
	const target = $derived(data.worksite?.committeeGoal ?? 5);
	const overall = $derived(supportReading(workers));
	const counts = $derived(assessmentCounts(workers));
	const coverage = $derived(coverageReading(workers, target));

	const categories = $derived(data.attributes.filter((a) => a.kind === 'category'));
	// The chosen Attribute is address state: changing the Select rewrites by=
	// in place, so a reload or a shared link opens the same reading.
	const grouping = createOverviewGrouping({
		categories: () => categories,
		initial: () => page.url.searchParams.get('by') ?? '',
		replaceUrl: replaceCurrentUrl
	});
	const attribute = $derived(grouping.attribute);
	const groups = $derived(groupReadings(workers, attribute, target, grouping.expandedIds));
	// The reading's identity is its unexpanded groups: opening a branch changes the rows
	// but not which reading this is, so the pager keeps its place.
	const rootGroups = $derived(
		grouping.expandedIds.length === 0 ? groups : groupReadings(workers, attribute, target)
	);

	// Agitations against the chosen Attribute's groups: one row per Agitation
	// held, one column per group, each cell the holders in that group.
	const matrix = $derived(agitationGroupMatrix({ workers }, data.agitations, attribute));

	const breakdown = createOverviewBreakdownCard({
		attributeId: () => attribute?.id,
		groupIds: () => rootGroups.map((group) => group.answerId),
		rowKeys: () => groups.map(groupRowKey)
	});
	const activeGroupReading = $derived(
		activeGroup !== undefined
			? groups.find((group) => group.answerId === activeGroup && group.needed > 0)
			: undefined
	);
	const activeGroupCoverage = $derived(
		activeGroupReading
			? {
					group: activeGroupReading.value,
					leaders: activeGroupReading.leaders,
					needed: activeGroupReading.needed
				}
			: undefined
	);

	// Clear linked group state on Attribute change or mode exit (3.12).
	$effect(() => {
		void attribute?.id;
		void focus.focused;
		pointerGroup = undefined;
		focusGroup = undefined;
	});

	const agitations = createOverviewAgitationsCard({
		attribute: () => attribute,
		matrix: () => matrix,
		locale: getLocale,
		allLabel: () => m.overview_dashboard_all()
	});

	/* The shell decides whether the bullseye is a chart backdrop behind the page or a
	   chart drawn in the page here, where there is nothing to drag; it also holds
	   the scale the wheel sets. */
	const view = bullseyeView();
	/* The shell's focus state: at rest this dashboard reads, focused it slides aside. */
	const focus = overviewFocus();
	/** The chart's own cell, and the region the wheel reads while the chart is drawn here. */
	let chartCell = $state<HTMLElement>();
	wireOverviewChartZoom({
		view,
		chart: () => chartCell,
		floorMatches: () => window.matchMedia(NO_SCROLL_FLOOR).matches
	});
</script>

<!-- The dashboard over the shell-owned floor: Overall support spans two columns
     beside Committee coverage, with the By-Attribute bands and the Agitations
     matrix below. The By list pages whole rows; the matrix scrolls vertically
     inside its card, so the page itself never scrolls on the no-scroll surface. -->
<div
	class="relative -mx-2 -mb-2 flex min-h-0 flex-1 flex-col lg:-mx-6 lg:-mb-6"
	data-dashboard-root
	class:fitted-dashboard={!view.shown}
	data-focused={focus.focused}
	data-overview-entrance-animation
	data-entrance-animation-state={claim.entranceAnimationState}
	data-entrance-animation-generation={claim.claimedGeneration ?? undefined}
>
	<!-- A scroller needs a tab stop, or a keyboard reader can neither reach nor scroll it. -->
	<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
	<div
		class={[
			'dashboard grid min-h-0 flex-1 grid-cols-[minmax(0,1.3fr)_minmax(0,1fr)_minmax(0,0.9fr)] grid-rows-[auto_minmax(0,1fr)] gap-3 px-4 pt-0 pb-4 lg:px-5 lg:pt-0 lg:pb-5',
			view.shown && 'lg:pr-8'
		]}
		data-dashboard
		onpointerover={(event) => (pointerGroup = groupAt(event.target))}
		onpointerleave={() => (pointerGroup = undefined)}
		onfocusin={(event) => (focusGroup = groupAt(event.target))}
		onfocusout={(event) => (focusGroup = groupAt(event.relatedTarget))}
		class:empty={!workers.length}
		style:--reading-height={workers.length
			? Math.max(18, 8.75 + Math.max(groups.length * 5.5, matrix.columns.length * 2.4)) + 'rem'
			: undefined}
		data-scroll-region={rootState.enlargedText ? '' : undefined}
		role={rootState.enlargedText ? 'region' : undefined}
		aria-label={rootState.enlargedText ? m.nav_overview() : undefined}
		tabindex={rootState.enlargedText ? 0 : undefined}
		inert={focus.focused}
	>
		<OverviewSupportCard
			{overall}
			{counts}
			{coverage}
			{target}
			{activeGroupCoverage}
			entranceAnimationState={claim.entranceAnimationState}
			entranceAnimationElapsed={claim.entranceAnimationElapsed}
			theme={rootState.theme}
			palette={rootState.palette}
			canFocus={view.shown}
		/>
		{#if workers.length}
			<OverviewBreakdownCard
				{grouping}
				{categories}
				{groups}
				card={breakdown}
				{activeGroup}
				reducedMotion={panCapability.reducedMotion}
				focused={focus.focused}
				theme={rootState.theme}
				palette={rootState.palette}
			/>
			<OverviewAgitationsCard
				card={agitations}
				{activeGroup}
				{matrix}
				{attribute}
				attributes={choiceAttributes(data.attributes)}
				workerCount={workers.length}
			/>
		{/if}
	</div>

	<!-- The fitted chart where the chart backdrop cannot be dragged: below the floor,
	     under reduced motion, or on a coarse pointer. Drawn after the dashboard
	     in the page flow, with every dot on screen. -->
	{#if !view.shown}
		<div class="no-scroll-chart" bind:this={chartCell}>
			<AssessmentBullseye
				workers={data.workers}
				class="h-full"
				zoom={view.zoom}
				entranceAnimationState={claim.entranceAnimationState}
				entranceAnimationElapsed={claim.entranceAnimationElapsed}
				onzoomkey={(next) => view.setZoom(next)}
			/>
		</div>
	{/if}
</div>

<!-- Reset zoom is a control over the chart rather than over the column. It shows
     here only for the fitted chart, where the chart backdrop cannot be dragged: below the
     Shell tier the page flows again, so it sits in that flow under the chart. The
     focused chart backdrop carries its own reset in the shell, at the lower right above
     the chart. At 1× there is nothing to reset, so the control is left out rather
     than standing disabled over the chart. The zoom lives in the shell's shared view
     context, so resetting writes that rather than touching the DOM. Its visible label
     names it; an aria-label override would break label-in-name. -->
{#if !view.shown && view.zoom !== 1}
	<Button
		variant="outline"
		size="sm"
		class="pointer-events-auto z-10 mt-2 min-h-tap self-end lg:fixed lg:right-6 lg:bottom-6 lg:mt-0 lg:min-h-8"
		onclick={() => view.setZoom(1)}
	>
		{m.overview_reset_zoom()}
	</Button>
{/if}

{#if page.url.searchParams.get('setup') === '1' && data.worksite}
	<WorksiteSetupDialog worksite={data.worksite} />
{/if}

<style>
	@media (width >= 64rem) and (height >= 40rem) {
		[data-dashboard-root]:not(.fitted-dashboard)
			.dashboard:not([data-scroll-region])
			> :global(section:nth-child(n + 3)) {
			max-height: var(--reading-height);
		}
	}
	.dashboard.empty {
		display: flex;
		align-items: center;
		justify-content: center;
	}
	.dashboard {
		--overview-figure-size: clamp(1.75rem, 3.2vw, 3rem);
	}
	.dashboard :global(.dashboard-card-header) {
		display: grid;
		grid-template-columns: minmax(0, 1fr) auto;
		min-height: 2rem;
		gap: 0.5rem;
		align-items: center;
		margin-bottom: 0.5rem;
	}
	.dashboard :global(.panel) {
		container-type: inline-size;
		/* The card is translucent over the bullseye's rings, which are white where the card
		   ends, so a plain rule hairline washes out there; a step toward the ink keeps the
		   edge whole at the right of the page, where the rings reach it. */
		border: 1px solid color-mix(in oklab, var(--ink) 12%, var(--rule));
		border-radius: 0.625rem;
		background: color-mix(in oklab, var(--panel) 84%, transparent);
		backdrop-filter: blur(8px);
		padding: 1rem 1.125rem;
	}
	@media (width >= 64rem) and (height >= 40rem) {
		.fitted-dashboard .dashboard {
			flex: 2 1 0;
			grid-template-rows: auto minmax(0, 1fr);
		}
		/* Guarantee at least one full breakdown row + header + pager before sharing height with the chart. */
		.fitted-dashboard .dashboard:not([data-scroll-region]) {
			min-height: min(27.5rem, calc(100% - 4rem));
		}
		.fitted-dashboard .no-scroll-chart {
			flex: 1 1 0;
			min-height: 0;
			align-self: stretch;
		}
	}
	/* Enlarged text: the dashboard is the one scroller; its rows take their own height. */
	.dashboard[data-scroll-region] {
		overflow-y: auto;
		grid-template-columns: minmax(0, 1fr);
		grid-template-rows: auto;
		align-content: start;
	}
	.dashboard[data-scroll-region] > :global(section) {
		grid-column: auto;
		min-height: 14rem;
	}
	.dashboard[data-scroll-region] > :global(section:first-child) {
		grid-template-columns: minmax(0, 1fr);
	}
	@media (width < 40rem) {
		.dashboard {
			grid-template-columns: minmax(0, 1fr);
			grid-template-rows: auto;
		}
		.dashboard > :global(section) {
			grid-column: auto;
			min-width: 0;
		}
		.dashboard > :global(section:first-child) {
			grid-template-columns: minmax(0, 1fr);
			gap: 1rem;
		}
	}
	@media (prefers-reduced-transparency: reduce), (forced-colors: active) {
		.dashboard :global(.panel) {
			background: var(--panel);
			backdrop-filter: none;
		}
	}
	@supports not (backdrop-filter: blur(1px)) {
		.dashboard :global(.panel) {
			background: var(--panel);
		}
	}
	/* Move the intact card to the column's origin. Neighbouring panels
	   clear earlier so the handoff has a single visual focus. */
	.dashboard {
		transition:
			transform var(--motion-travel) cubic-bezier(0.22, 1, 0.36, 1) 80ms,
			opacity var(--motion-base) var(--ease-out) 60ms;
	}
	.dashboard > :global(section:not([data-coverage-card])) {
		transition: opacity var(--motion-base) var(--ease-out) 160ms;
	}
	@media (min-width: 64rem) and (min-height: 40rem) {
		[data-focused='true'] .dashboard {
			transform: translateX(var(--coverage-shift, 0px));
			opacity: 0;
			transition-delay: 0s, 160ms;
		}
		[data-focused='true'] .dashboard > :global(section:not([data-coverage-card])) {
			opacity: 0;
			transition-delay: 0s;
		}
	}
	/* The focus change is instant under reduced motion. */
	@media (prefers-reduced-motion: reduce) {
		:global(html:not([data-motion='full'])) .dashboard {
			transition-duration: 1ms;
			transition-delay: 0s;
		}
	}
	:global(html[data-motion='reduce']) .dashboard {
		transition-duration: 1ms;
		transition-delay: 0s;
	}
</style>
