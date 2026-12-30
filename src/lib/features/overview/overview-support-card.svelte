<script lang="ts">
	import { firstWorkerHref } from '#lib/shared/workers/first-worker-link.svelte.ts';
	import ContactCsvImportDialog from '#lib/features/workers/contact-import/contact-csv-import-dialog.svelte';
	import UserPlusIcon from '@lucide/svelte/icons/user-plus';
	import UploadIcon from '@lucide/svelte/icons/upload';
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
	import OverviewSegmentBar from './overview-segment-bar.svelte';
	import { overviewFocus } from './overview-focus.svelte.ts';
	import { segmentHref } from './summary-links.ts';

	let {
		overall,
		counts,
		coverage,
		target,
		activeGroupCoverage,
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
		activeGroupCoverage?: { group: string; leaders: number; needed: number };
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
	let importOpen = $state(false);

	/* The Overall support figure counts up along the support band's timing curve
	   while the entrance animation runs, then reads the exact value. */
	const supportFinal = $derived(Math.round(overall.rate * 100));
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

	const coverageCaptionRest = $derived(
		coverage.gap < 0
			? m.overview_coverage_short({
					leaders:
						coverage.leaders === 1 ? assessmentLabel('Leader') : assessmentGroupLabel('Leader'),
					count: -coverage.gap
				})
			: coverage.needed > 0
				? m.overview_target_met()
				: ''
	);
	const coverageCaptionText = $derived(
		activeGroupCoverage
			? m.overview_group_coverage_inline({
					group: activeGroupCoverage.group,
					leaders: activeGroupCoverage.leaders,
					needed: activeGroupCoverage.needed
				})
			: coverageCaptionRest
	);
	const coverageUnitParts = $derived.by(() => {
		const full = m.overview_coverage_units({
			leaders: coverage.leaders,
			needed: coverage.needed
		});
		const slashIndex = full.indexOf('/');
		if (slashIndex === -1) return { lead: full, rest: '' };
		return {
			lead: full.slice(0, slashIndex),
			rest: full.slice(slashIndex)
		};
	});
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
			const start = parseFloat(getComputedStyle(node).fontSize);
			if (node.scrollWidth <= node.clientWidth + 1 || start <= FIGURE_MIN_PX) return;
			let low = FIGURE_MIN_PX;
			let high = start;
			let best = FIGURE_MIN_PX;
			while (high - low > 0.5) {
				const mid = Math.floor(((low + high) / 2) * 2) / 2;
				node.style.fontSize = `${mid}px`;
				if (node.scrollWidth <= node.clientWidth + 1) {
					best = mid;
					low = mid + 0.5;
				} else {
					high = mid - 0.5;
				}
			}
			node.style.fontSize = `${best}px`;
		};
		fit(target);
		const observer = new ResizeObserver(() => fit(target));
		observer.observe(row);
		return () => observer.disconnect();
	});
</script>

{#if overall.total === 0}
	<section
		class="panel summary-panel empty-support flex w-full max-w-lg flex-col items-center gap-5 text-center"
		aria-label={m.overview_support_title()}
	>
		<h2 class="text-xl font-semibold tracking-headline">{m.overview_support_empty()}</h2>
		<div class="flex flex-wrap items-center justify-center gap-2">
			<Button tapTarget="regular" href={firstWorkerHref()} data-add-first-worker>
				<UserPlusIcon />{m.workers_add_first_worker()}
			</Button>
			<Button variant="outline" tapTarget="regular" onclick={() => (importOpen = true)}>
				<UploadIcon />{m.shell_import_contacts()}
			</Button>
		</div>
	</section>
{:else}
	<section
		class="panel summary-panel col-span-2 grid grid-cols-[auto_1fr] items-center gap-x-8"
		aria-label={m.overview_support_title()}
	>
		<div class="self-start">
			<div class="dashboard-card-header">
				<h2 class="section-title min-w-0 truncate">{m.overview_support_title()}</h2>
			</div>
			<Tooltip.Root>
				<Tooltip.Trigger
					class="block cursor-default rounded-sm text-start text-[length:var(--overview-figure-size,clamp(2rem,28cqw,3.75rem))] leading-none font-[620] tracking-[-0.065em] tabular-nums focus-visible:ring-2 focus-visible:ring-focus focus-visible:outline-none"
					aria-label="{supportFinal}% — {m.overview_support_count({
						support: overall.support,
						total: overall.total
					})}"
					data-support-figure
				>
					{supportPercent}<span class="pct-sign">%</span>
				</Tooltip.Trigger>
				<Tooltip.Content>
					{m.overview_support_count({ support: overall.support, total: overall.total })}
				</Tooltip.Content>
			</Tooltip.Root>
		</div>
		<div class="self-center sm:mt-4">
			<OverviewSegmentBar
				{counts}
				height="h-12 text-sm"
				labelled
				hrefFor={(option) => segmentHref(undefined, option)}
				linkLabel={(option, count) =>
					m.overview_segment_link_all({
						count,
						standing: count === 1 ? assessmentLabel(option) : assessmentGroupLabel(option)
					})}
				{theme}
				{palette}
			/>
		</div>
	</section>

	<section
		class="panel summary-panel flex flex-col overflow-hidden"
		aria-label={m.domain_committee_coverage()}
		data-coverage-card
	>
		<div class="flex min-h-0 flex-1 flex-col">
			<div class="dashboard-card-header shrink-0">
				<h2 class="section-title min-w-0 truncate whitespace-nowrap">
					{m.domain_committee_coverage()}
				</h2>
				{#if canFocus}
					<Tooltip.Root>
						<Tooltip.Trigger
							type="button"
							data-focus-toggle
							class="-mr-1.5 grid size-7 shrink-0 place-items-center rounded-control text-ink-3 transition-colors hover:bg-inset hover:text-ink focus-visible:ring-2 focus-visible:ring-focus focus-visible:outline-none motion-reduce:transition-none [@media(pointer:coarse)]:size-tap"
							aria-label={m.overview_focus_bullseye()}
							onclick={() => focus.toggle()}
						>
							<TargetIcon class="size-4" />
						</Tooltip.Trigger>
						<Tooltip.Content side="top">{m.overview_focus_tooltip()}</Tooltip.Content>
					</Tooltip.Root>
				{/if}
			</div>
			<div class="flex min-w-0 shrink-0 items-baseline gap-2.5" data-coverage-figure>
				<span
					bind:this={units}
					class="block min-w-0 text-[length:clamp(1.25rem,8.5cqw,1.75rem)] leading-none font-semibold tracking-headline whitespace-nowrap tabular-nums"
					data-coverage-units
				>
					<span class="whitespace-nowrap">
						{coverageUnitParts.lead}
					</span>{#if coverageUnitParts.rest}
						<span class="text-ink-2">{coverageUnitParts.rest}</span>{/if}
				</span>
				{#if coverage.needed > 0 && coverage.gap >= 0}
					<CheckIcon
						class="size-5 shrink-0 self-center text-state-success"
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
			<p
				class="mt-2 h-5 shrink-0 truncate text-xs leading-5 text-ink-3 @[12rem]:mt-1"
				title={activeGroupCoverage ? coverageCaptionText : undefined}
				data-coverage-caption
			>
				{coverageCaptionText}
			</p>
		</div>
	</section>
{/if}
{#if importOpen}
	<ContactCsvImportDialog bind:open={importOpen} />
{/if}

<style>
	section.empty-support.panel {
		padding-block: clamp(2rem, 8vh, 4rem);
	}
	/* The card is locked: a large Committee adapts inside the dot zone, never by
	   growing Row 1 and squeezing the panels below. */
	section[data-coverage-card] {
		--coverage-card-h: 9.5rem;
		min-height: var(--coverage-card-h);
		align-self: start;
	}
	@media (width >= 64rem) and (height >= 40rem) {
		section[data-coverage-card] {
			height: var(--coverage-card-h);
		}
	}
	/* The percent sign shares the baseline and cap height of the figure. */
	.pct-sign {
		font-weight: 500;
	}
</style>
