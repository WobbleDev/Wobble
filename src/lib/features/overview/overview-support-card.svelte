<script lang="ts">
	import { firstWorkerHref } from '#lib/shared/workers/first-worker-link.svelte.ts';
	import CheckIcon from '@lucide/svelte/icons/check';
	import TargetIcon from '@lucide/svelte/icons/target';
	import { Button } from '#lib/components/ui/button/index.ts';
	import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
	import { assessmentGroupLabel, assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { leaderTarget } from './support-summary.ts';
	import {
		entranceAnimationCountUp,
		type DashboardTheme
	} from './overview-dashboard-presentation.ts';
	import CoverageMarks from './coverage-marks.svelte';
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import OverallAssessments from './overall-assessments.svelte';
	import { overviewFocus } from './overview-focus.svelte.ts';

	let {
		overall,
		counts,
		coverage,
		target,
		entranceAnimationState,
		entranceAnimationElapsed,
		theme,
		palette,
		canFocus = false
	}: {
		overall: { rate: number; total: number; support: number };
		counts: Record<AssessmentOption, number>;
		coverage: { leaders: number; needed: number; gap: number };
		target: number;
		entranceAnimationState: string;
		entranceAnimationElapsed: number;
		theme: DashboardTheme;
		palette: 'default' | 'colorblind';
		/** Whether the bullseye can take focus here: the chart backdrop is drawn behind the page. */
		canFocus?: boolean;
	} = $props();

	/* The way into My Committee stands on the coverage card, which then flies to the
	   column's head; the column's own head holds the way back. */
	const focus = overviewFocus();

	/* The Overall support figure counts up along the support band's timing curve
	   while the entrance animation runs, then reads the exact value. */
	const supportFinal = $derived(Math.round(overall.rate * 100));
	const supportCount = $derived(
		overall.total === 1
			? m.overview_support_count_one({ support: overall.support })
			: m.overview_support_count({ support: overall.support, total: overall.total })
	);
	const supportPercent = $derived(
		entranceAnimationState === 'running'
			? entranceAnimationCountUp(supportFinal, entranceAnimationElapsed)
			: supportFinal
	);

	const coverageBasis = $derived(
		leaderTarget(target) === 1
			? m.overview_coverage_basis_one()
			: m.overview_coverage_basis_other({ count: leaderTarget(target) })
	);
	const coverageTooltip = $derived(
		m.overview_coverage_tooltip({ leaders: coverage.leaders, needed: coverage.needed })
	);
	/* The accessible name carries the whole reading, including a shortfall. */
	const coverageLabel = $derived(
		[
			coverageTooltip,
			coverage.gap < 0
				? m.overview_coverage_short({
						leaders:
							coverage.leaders === 1 ? assessmentLabel('Leader') : assessmentGroupLabel('Leader'),
						count: -coverage.gap
					})
				: ''
		]
			.filter(Boolean)
			.join(' · ')
	);

	/* The figure reads the card's width, so a four-digit reading each side steps the type
	   down until the whole line, and its check, fit. The row keeps its height, so neither
	   header line moves. */
	const FIGURE_MIN_PX = 11;
	let units = $state<HTMLElement>();
	$effect(() => {
		// A new reading re-fits; the row's own width change does too.
		void coverage.leaders;
		void coverage.needed;
		const target = units;
		const row = target?.parentElement;
		if (!target || !row) return;
		const fit = (node: HTMLElement) => {
			node.style.fontSize = '';
			let size = parseFloat(getComputedStyle(node).fontSize);
			while (node.scrollWidth > node.clientWidth + 1 && size > FIGURE_MIN_PX) {
				size = Math.max(FIGURE_MIN_PX, size - 0.5);
				node.style.fontSize = `${size}px`;
			}
		};
		fit(target);
		const observer = new ResizeObserver(() => fit(target));
		observer.observe(row);
		return () => observer.disconnect();
	});
</script>

<!-- Support and coverage -->
<section
	class="panel col-span-2 grid grid-cols-[auto_minmax(0,1fr)] items-center gap-x-5 max-md:grid-cols-1 max-md:gap-y-3"
	aria-label={m.overview_support_title()}
>
	<div>
		<h2 class="section-title">{m.overview_support_title()}</h2>
		{#if overall.total === 0}
			<p class="mt-2 max-w-[40ch] text-sm text-ink-2">{m.overview_support_empty()}</p>
			<Button
				variant="outline"
				size="sm"
				class="mt-2 min-h-tap lg:min-h-8"
				href={firstWorkerHref()}
				data-add-first-worker
			>
				{m.workers_add_first_worker()}
			</Button>
		{:else}
			<Tooltip.Root>
				<Tooltip.Trigger
					class="mt-1 block cursor-default rounded-sm text-start tabular-nums focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none max-md:flex max-md:items-center max-md:gap-3"
					aria-label="{supportFinal}% — {supportCount}"
					data-support-figure
				>
					<span
						class="block text-[clamp(2rem,18cqw,3rem)] leading-none font-semibold tracking-headline"
					>
						{supportPercent}<span class="pct-sign">%</span>
					</span>
					<!-- Keep the figure's height stable while the percentage counts up. -->
					<span
						data-support-count
						class:invisible={supportPercent !== supportFinal}
						class="mt-1 block text-[0.8125rem] leading-4 text-ink-2">{supportCount}</span
					>
				</Tooltip.Trigger>
				<Tooltip.Content class="max-w-xs">{m.overview_summary_help_support()}</Tooltip.Content>
			</Tooltip.Root>
		{/if}
	</div>
	{#if overall.total > 0}
		<OverallAssessments {counts} {theme} {palette} />
	{/if}
</section>

<section
	class="panel flex flex-col overflow-hidden"
	aria-label={m.domain_committee_coverage()}
	data-coverage-card
>
	<div class="flex min-h-0 flex-1 flex-col">
		<div class="flex h-7 shrink-0 items-start justify-between gap-2">
			<h2 class="section-title min-w-0 truncate whitespace-nowrap">
				{m.domain_committee_coverage()}
			</h2>
			{#if canFocus}
				<Tooltip.Root>
					<Tooltip.Trigger
						type="button"
						data-focus-toggle
						class="-mt-1.5 -mr-2 grid size-8 shrink-0 place-items-center rounded-control text-ink-3 transition-colors hover:bg-inset hover:text-ink focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none motion-reduce:transition-none"
						aria-label={m.overview_focus_bullseye()}
						onclick={() => focus.toggle()}
					>
						<TargetIcon class="size-4" />
					</Tooltip.Trigger>
					<Tooltip.Content side="top">{m.overview_focus_tooltip()}</Tooltip.Content>
				</Tooltip.Root>
			{/if}
		</div>
		<div class="mt-1 flex h-7 min-w-0 shrink-0 items-center gap-2.5 leading-7" data-coverage-figure>
			<span
				bind:this={units}
				class="-my-1 block min-w-0 truncate py-1 text-[clamp(1rem,8.5cqw,1.75rem)] leading-none font-semibold tracking-headline whitespace-nowrap tabular-nums"
				data-coverage-units
				>{m.overview_coverage_units({
					leaders: coverage.leaders,
					needed: coverage.needed
				})}</span
			>
			{#if coverage.needed > 0 && coverage.gap >= 0}
				<CheckIcon
					class="size-5 shrink-0 text-state-success"
					role="img"
					aria-label={m.overview_target_met()}
				/>
			{/if}
		</div>
		<div class="relative mt-2 min-h-0 flex-1">
			<CoverageMarks
				fit
				leaders={coverage.leaders}
				needed={coverage.needed}
				label={coverageLabel}
				tooltip={coverageTooltip}
				detail={coverageBasis}
			/>
		</div>
	</div>
</section>

<style>
	/* The card is locked: a large Committee adapts inside the dot zone, never by
	   growing Row 1 and squeezing the panels below. */
	section[data-coverage-card] {
		--coverage-card-h: 7.75rem;
		height: var(--coverage-card-h);
		align-self: start;
	}
	/* The sign rides at the figure's cap height, a step down, so the number leads. */
	.pct-sign {
		font-size: 0.55em;
		vertical-align: 0.62em;
		margin-inline-start: 0.04em;
		font-weight: 500;
	}
</style>
