<script lang="ts">
	/**
	 * My Committee: the Leaders, in a column beside the focused bullseye. It stands
	 * at the left of the frame, above the chart, and reads the same Workers
	 * the chart does. A row pins that Leader on the chart, as a click on their dot does,
	 * and the chart glides to them.
	 */
	import CheckIcon from '@lucide/svelte/icons/check';
	import LayoutDashboardIcon from '@lucide/svelte/icons/layout-dashboard';
	import Link2Icon from '@lucide/svelte/icons/link-2';
	import { page } from '$app/state';
	import type { Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { assessmentGroupLabel, assessmentLabel } from '#lib/i18n/assessment.ts';
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { getLocale } from '#lib/paraglide/runtime.js';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { assessmentColorFor } from '#lib/shared/workers/assessment.ts';
	import CoverageMarks from './coverage-marks.svelte';
	import { overviewFocus } from './overview-focus.svelte.ts';
	import { committeeReading } from './committee-members.ts';
	import { resolveGroupingAttribute } from './overview-grouping.svelte.ts';

	let {
		workers,
		attributes,
		target
	}: {
		workers: readonly Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		target: number;
	} = $props();

	const focus = overviewFocus();
	/* The column groups by the Attribute the dashboard reads, named by the same address. */
	const attribute = $derived(
		resolveGroupingAttribute(
			attributes.filter((candidate) => candidate.kind === 'category'),
			page.url.searchParams.get('by') ?? ''
		)
	);
	const reading = $derived(committeeReading(workers, attribute, target, getLocale()));
	const short = $derived(-reading.coverage.gap);
	const noLeaders = $derived(reading.coverage.leaders === 0);
	/** How many of a Leader's ties stand in one ring, in words: "2 Supporters". */
	const ringCount = (assessment: Parameters<typeof assessmentLabel>[0], count: number) =>
		`${count} ${count === 1 ? assessmentLabel(assessment) : assessmentGroupLabel(assessment)}`;
	/** The most names the pinned row spells out before the rest are a count. */
	const NAMED = 6;

	/* The column sits over the dashboard's own box, so it is measured from it: the
	   dashboard root's top and left, and the room under the cards' padding. */
	let box = $state<{ top: number; left: number; height: number } | null>(null);
	/* The figure keeps the size it has on the Committee coverage card, so nothing changes
	   typeface under the reader's eye while the card becomes this head. The card sizes it
	   by its own width, so it is read from the card rather than declared a second time. */
	let figureSize = $state<string | undefined>();
	let column = $state<HTMLElement>();
	let region = $state<HTMLElement>();

	/* The list scrolls when the column is short: fade its foot while more lies below. */
	let more = $state(false);

	$effect(() => {
		// Rows open and close with the pin, so the measure is redone with it.
		void [reading, focus.pinnedWorkerId];
		if (!region) return;
		const node = region;
		function measure() {
			more = node.scrollTop + node.clientHeight < node.scrollHeight - 1;
		}
		measure();
		node.addEventListener('scroll', measure, { passive: true });
		const observer = new ResizeObserver(measure);
		observer.observe(node);
		return () => {
			node.removeEventListener('scroll', measure);
			observer.disconnect();
		};
	});

	let seen: boolean | undefined;
	let focusTarget: string | null = null;
	$effect.pre(() => {
		const focused = focus.focused;
		// The first run is the page arriving, not a change of focus.
		if (seen === undefined || seen === focused || !column) {
			seen = focused;
			return;
		}
		seen = focused;

		// Keyboard focus follows the control that took it: the card's toggle and the head's
		// back button are two stops on one switch, and the one that was pressed goes inert.
		const active = document.activeElement;
		// Only a keyboard reader needs it: after a click the pointer has said where it is.
		const keyboard = active?.matches(':focus-visible') ?? false;
		focusTarget = !keyboard
			? null
			: active?.matches('[data-focus-toggle]')
				? '[data-focus-back]'
				: active && column.contains(active)
					? '[data-focus-toggle]'
					: null;
	});
	$effect(() => {
		void focus.focused;
		const selector = focusTarget;
		focusTarget = null;
		if (!selector) return;
		document.querySelector<HTMLElement>(selector)?.focus();
	});

	$effect(() => {
		const parent = column?.offsetParent;
		if (!parent) return;
		function measure() {
			const root = document.querySelector('[data-dashboard-root]');
			const frame = parent?.getBoundingClientRect();
			const dashboard = root?.querySelector<HTMLElement>('[data-dashboard]');
			if (!root || !frame || !dashboard) {
				box = null;
				return;
			}
			// Both cards share a grid. Their layout offsets stay stable through a
			// reversal, even while their screen positions are changing.
			const card = dashboard.querySelector<HTMLElement>('[data-coverage-card]');
			const first = dashboard.querySelector<HTMLElement>('section');
			if (card && first) {
				dashboard.style.setProperty('--coverage-shift', first.offsetLeft - card.offsetLeft + 'px');
			}
			const units = root.querySelector('[data-coverage-units]');
			figureSize = units ? getComputedStyle(units).fontSize : undefined;
			const rect = root.getBoundingClientRect();
			// Land on the dashboard's content edge, even mid-transition or at a different density.
			const style = getComputedStyle(dashboard);
			const top = parseFloat(style.paddingTop);
			box = {
				top: rect.top - frame.top + top,
				left: rect.left - frame.left + parseFloat(style.paddingLeft),
				height: Math.max(0, rect.height - top - parseFloat(style.paddingBottom))
			};
		}
		measure();
		const observer = new ResizeObserver(measure);
		observer.observe(parent);
		const root = document.querySelector('[data-dashboard-root]');
		if (root) observer.observe(root);
		return () => observer.disconnect();
	});
</script>

<aside
	bind:this={column}
	class="committee-column absolute z-[4] flex w-[min(21rem,calc(100%-2rem))] flex-col rounded-surface border border-edge border-t-ink px-[1.125rem] py-4 shadow-[inset_0_1px_var(--ink)]"
	data-material="glass"
	class:is-focused={focus.focused}
	style={box
		? `top: ${box.top}px; left: ${box.left}px; max-height: ${box.height}px`
		: 'visibility: hidden'}
	aria-labelledby="committee-title"
	data-committee-column
	inert={!focus.focused}
	aria-hidden={!focus.focused}
>
	<!-- The head reads as the Committee coverage card does: the title, then the figure
	     at its size, then the marks. -->
	<header class="flex flex-col pb-4" class:border-b={!noLeaders} class:border-rule={!noLeaders}>
		<div class="flex items-start justify-between gap-2">
			<h2 id="committee-title" class="section-title">{m.overview_committee_title()}</h2>
			<!-- The way back, where the card's way in stood, so the two read as one control. -->
			<Tooltip.Root>
				<Tooltip.Trigger
					type="button"
					data-focus-back
					class="-mt-1.5 -mr-2 grid size-8 shrink-0 place-items-center rounded-control text-ink-3 transition-colors hover:bg-inset hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus motion-reduce:transition-none"
					aria-label={m.overview_show_dashboard()}
					onclick={() => focus.blur()}
					onkeydown={(event) => {
						/* The tooltip trigger swallows Escape to close its own tip; here Escape
						   also leaves, as it does from anywhere else on the focused Overview. */
						if (event.key === 'Escape') focus.blur();
					}}
				>
					<LayoutDashboardIcon class="size-4" />
				</Tooltip.Trigger>
				<Tooltip.Content side="top">{m.overview_show_dashboard()}</Tooltip.Content>
			</Tooltip.Root>
		</div>
		<div class="mt-1 flex items-center gap-2.5" data-committee-coverage>
			<span
				class="leading-none font-semibold tracking-headline tabular-nums"
				style:font-size={figureSize}
			>
				{m.overview_coverage_units({
					leaders: reading.coverage.leaders,
					needed: reading.coverage.needed
				})}
			</span>
			{#if reading.coverage.needed > 0 && reading.coverage.gap >= 0}
				<CheckIcon
					class="size-5 shrink-0 text-state-success"
					role="img"
					aria-label={m.overview_target_met()}
				/>
			{/if}
		</div>
		{#if reading.coverage.needed > 0}
			<div class="mt-2 flex flex-wrap items-center justify-between gap-x-3 gap-y-2">
				<CoverageMarks
					leaders={reading.coverage.leaders}
					needed={reading.coverage.needed}
					size="size-4"
					label={m.overview_coverage_tooltip({
						leaders: reading.coverage.leaders,
						needed: reading.coverage.needed
					})}
				/>
				{#if short > 0}
					<p class="shrink-0 text-xs text-ink-3" data-committee-short>
						{short === 1
							? m.overview_committee_short_one()
							: m.overview_committee_short_many({ count: short })}
					</p>
				{/if}
			</div>
		{/if}
	</header>

	{#if noLeaders}
		<p class="mt-4 text-sm text-ink-2" data-committee-empty>{m.overview_committee_empty()}</p>
	{:else}
		<!-- The rows are buttons, so the list has tab stops already and needs none of its own. -->
		<div
			bind:this={region}
			data-scroll-region
			data-committee-rows
			class="-mx-2.5 flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto pt-2 pb-0.5"
			style:mask-image={more
				? 'linear-gradient(to bottom, #000 calc(100% - 2rem), transparent)'
				: undefined}
		>
			{#each reading.sections as section, index (section.key)}
				{#if index > 0}
					<!-- A hairline between groups, as under the head. -->
					<div class="mx-2.5 border-t border-rule" aria-hidden="true"></div>
				{/if}
				<section aria-label={section.label ?? m.overview_committee_title()} data-committee-section>
					{#if section.label !== null}
						<h3
							class="flex items-center justify-between gap-3 px-2.5 pb-1.5 font-mono text-xs tracking-key text-ink-2 uppercase"
						>
							<span class="truncate">{section.label}</span>
							<span
								class="flex shrink-0 items-center gap-1 tabular-nums"
								data-committee-group-coverage
								aria-label={m.overview_coverage_tooltip({
									leaders: section.leaders,
									needed: section.needed
								})}
							>
								<span aria-hidden="true">{section.leaders} / {section.needed}</span>
								{#if section.needed > 0 && section.leaders >= section.needed}
									<CheckIcon class="size-3 text-state-success" aria-hidden="true" />
								{/if}
							</span>
						</h3>
					{/if}
					<ul class="flex flex-col gap-px">
						{#each section.members as member, row (member.id)}
							{@const pinned = focus.pinnedWorkerId === member.id}
							<!-- The pinned row and the step it opens share one band. -->
							<li
								style:--step={Math.min(index + row, 5)}
								class="rounded-control"
								class:bg-inset={pinned}
							>
								<button
									type="button"
									class="flex w-full min-w-0 items-center gap-3 rounded-control px-2.5 py-2 text-start transition-colors hover:bg-inset focus-visible:ring-2 focus-visible:ring-focus focus-visible:ring-inset focus-visible:outline-none motion-reduce:transition-none"
									aria-pressed={pinned}
									aria-expanded={member.ties > 0 ? pinned : undefined}
									data-committee-member={member.id}
									onclick={() => focus.togglePin(member.id)}
								>
									<SwatchDot color={assessmentColorFor('Leader')} />
									<span class="min-w-0 flex-1">
										<span
											class="block truncate text-sm leading-5 font-medium text-ink"
											title={member.name}
										>
											{member.name}
										</span>
										{#if member.reach.length > 0}
											<!-- Who the ties reach, as the chart's own colours: a count per ring. -->
											<span
												class="flex items-center gap-2.5 text-xs leading-4 text-ink-3 tabular-nums"
												data-committee-reach
											>
												{#each member.reach as ring (ring.assessment)}
													<span
														class="inline-flex items-center gap-1"
														title={ringCount(ring.assessment, ring.count)}
													>
														<SwatchDot color={assessmentColorFor(ring.assessment)} />
														<span class="sr-only">{ringCount(ring.assessment, ring.count)}</span>
														<span aria-hidden="true">{ring.count}</span>
													</span>
												{/each}
											</span>
										{/if}
									</span>
									{#if member.ties > 0}
										<span
											class="flex shrink-0 items-center gap-1 text-xs text-ink-3 tabular-nums"
											data-committee-ties={member.ties}
											title={member.ties === 1
												? m.overview_committee_ties_one()
												: m.overview_committee_ties_many({ count: member.ties })}
										>
											<Link2Icon class="size-3.5" aria-hidden="true" />
											<span class="sr-only">
												{member.ties === 1
													? m.overview_committee_ties_one()
													: m.overview_committee_ties_many({ count: member.ties })}
											</span>
											<span aria-hidden="true">{member.ties}</span>
										</span>
									{/if}
								</button>
								{#if pinned && member.ties > 0}
									<!-- The pinned Leader opens one step: how far the ties reach, and who. -->
									<div class="pr-2.5 pb-2 pl-8 text-xs leading-4 text-ink-2" data-committee-detail>
										{#if member.furthest}
											<p>
												{m.overview_committee_reach({
													assessment: assessmentGroupLabel(member.furthest)
												})}
											</p>
										{/if}
										<p class="mt-0.5 text-pretty text-ink-3">
											{member.tied
												.slice(0, NAMED)
												.map((tied) => tied.name)
												.join(', ')}{#if member.tied.length > NAMED}
												<span class="ms-1 tabular-nums">+{member.tied.length - NAMED}</span>{/if}
										</p>
									</div>
								{/if}
							</li>
						{:else}
							<li
								class="flex items-center gap-3 px-2.5 py-1.5 text-xs text-ink-3"
								data-committee-gap
							>
								<span class="size-2.5 shrink-0 rounded-full border border-ink-3" aria-hidden="true"
								></span>
								{m.overview_committee_gap()}
							</li>
						{/each}
					</ul>
				</section>
			{/each}
		</div>
	{/if}
</aside>

<style>
	/* The dashboard delivers the coverage figure. Open the list beneath it
	   without scaling its type or moving the target for the back button. */
	.committee-column {
		opacity: 0;
		clip-path: inset(0 0 max(0px, 100% - 7.75rem) 0 round var(--radius-surface));
		transition:
			opacity var(--motion-fast) var(--ease-out),
			clip-path var(--motion-base) var(--ease-out);
	}
	.committee-column.is-focused {
		opacity: 1;
		clip-path: inset(0 0 0 0 round var(--radius-surface));
		transition:
			opacity var(--motion-base) var(--ease-out) 180ms,
			clip-path var(--motion-slow) var(--ease-out) 200ms;
	}
	[data-committee-rows] li {
		opacity: 0;
		translate: 0 4px;
		transition:
			opacity var(--motion-fast),
			translate var(--motion-fast);
	}
	.is-focused [data-committee-rows] li {
		opacity: 1;
		translate: none;
		transition-delay: calc(260ms + var(--step) * 24ms);
	}
	@media (prefers-reduced-transparency: reduce), (forced-colors: active) {
		.committee-column {
			background: var(--panel);
			backdrop-filter: none;
		}
	}
</style>
