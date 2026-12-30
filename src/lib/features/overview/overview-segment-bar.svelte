<script lang="ts">
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import { assessmentGroupLabel } from '#lib/i18n/assessment.ts';
	import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
	import { assessmentColorFor, isSupportAssessment } from '#lib/shared/workers/assessment.ts';
	import {
		segmentFill,
		segmentLabelTone,
		segments,
		showsSegmentCount,
		toneClass,
		type DashboardTheme
	} from './overview-dashboard-presentation.ts';

	let {
		counts,
		height,
		labelled = false,
		neutral = false,
		hrefFor,
		linkLabel,
		theme,
		palette
	}: {
		counts: Record<AssessmentOption, number>;
		height: string;
		labelled?: boolean;
		neutral?: boolean;
		/** Each segment opens its Workers: the address that standing's segment leads to. */
		hrefFor?: (option: AssessmentOption) => string;
		/** What the segment's link opens, for its accessible name. */
		linkLabel?: (option: AssessmentOption, count: number) => string;
		theme: DashboardTheme;
		palette: 'default' | 'colorblind';
	} = $props();

	const total = $derived(Object.values(counts).reduce((n, x) => n + x, 0));
	const parts = $derived(segments(counts));
</script>

<div class={['flex w-full gap-0.5', height, neutral ? 'neutral-bar' : 'overall-bar']}>
	{#each parts as s (s.option)}
		{@const href = hrefFor?.(s.option)}
		{@const name =
			href && linkLabel
				? linkLabel(s.option, s.count)
				: `${s.count} ${assessmentGroupLabel(s.option)}`}
		<Tooltip.Root>
			<Tooltip.Trigger>
				{#snippet child({ props })}
					<svelte:element
						this={href ? 'a' : 'button'}
						{...props}
						{href}
						type={href ? undefined : 'button'}
						class="seg {isSupportAssessment(s.option) ? 'support' : ''} {s.option === 'Unassessed'
							? 'unassessed'
							: ''} flex h-full min-w-0 items-center justify-center tabular-nums
							{neutral
							? 'font-mono font-bold ' + toneClass(segmentLabelTone(s.option, palette), 'text-ink')
							: 'font-mono font-medium tracking-[-0.04em] text-ink'}"
						style="flex: {s.count} 0 0; --seg: {neutral
							? segmentFill(s.option, theme, palette)
							: assessmentColorFor(s.option)}"
						aria-label={name}
						data-segment={s.option}
					>
						{#if labelled && showsSegmentCount(s.count, total)}<span class="seg-count">
								{s.count}
							</span>{/if}
					</svelte:element>
				{/snippet}
			</Tooltip.Trigger>
			<Tooltip.Content>{assessmentGroupLabel(s.option)}</Tooltip.Content>
		</Tooltip.Root>
	{/each}
</div>

<style>
	/* Segments render through tooltip triggers, so these selectors are global. */
	:global(.seg) {
		transition:
			background-color var(--motion-fast) var(--ease-out),
			flex-grow var(--motion-slow) var(--ease-out);
	}
	/* The colour and the printed count share one target. Position the
	   colour above the type so even the lightest fill keeps full contrast. */
	:global(.overall-bar .seg) {
		position: relative;
		align-items: flex-end;
	}
	:global(.overall-bar .seg::before) {
		content: '';
		position: absolute;
		inset: 0 0 auto;
		height: 1.25rem;
		background-color: var(--seg);
	}
	:global(.overall-bar .seg:hover),
	:global(.overall-bar .seg:focus-visible) {
		background-color: var(--inset);
	}
	:global(.neutral-bar .seg:hover),
	:global(.neutral-bar .seg:focus-visible) {
		text-decoration: underline;
	}
	:global(.seg:focus-visible) {
		outline: 2px solid var(--focus);
		outline-offset: 0;
	}
	/* Every segment, including Unassessed, keeps its share of the same
	   population in every state. Hover/focus changes paint only. Separators
	   overlay the segments so they never participate in flex sizing. */
	:global(.neutral-bar) {
		gap: 0;
	}
	:global(.neutral-bar .seg) {
		position: relative;
		background-color: var(--rule);
	}
	:global(.neutral-bar .seg.support) {
		background: var(--ink);
	}
	:global(.neutral-bar .seg + .seg) {
		box-shadow: inset 1px 0 var(--panel);
	}
	/* Group bars reveal the individual colours and counts on hover or focus. */
	:global(.breakdown-row:hover .neutral-bar .seg),
	:global(.breakdown-row:focus-within .neutral-bar .seg),
	:global(.neutral-bar:hover .seg),
	:global(.neutral-bar:focus-within .seg) {
		background-color: var(--seg);
	}
	:global(.neutral-bar .seg-count) {
		opacity: 0;
		transition: opacity var(--motion-fast) var(--ease-out);
	}
	:global(.neutral-bar:hover .seg-count),
	:global(.neutral-bar:focus-within .seg-count) {
		opacity: 1;
	}
	@media (pointer: coarse) {
		:global(.neutral-bar) {
			height: var(--tap-target);
		}
	}
	@media (forced-colors: active) {
		:global(.overall-bar .seg::before),
		:global(.neutral-bar .seg) {
			forced-color-adjust: none;
			outline: 1px solid CanvasText;
			outline-offset: -1px;
		}
	}
</style>
