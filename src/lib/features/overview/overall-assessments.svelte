<script lang="ts">
	import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
	import { assessmentGroupLabel, assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import {
		segmentFill,
		segmentLabelTone,
		showsSegmentCount,
		supportBand,
		toneClass,
		type DashboardTheme
	} from './overview-dashboard-presentation.ts';
	import { segmentHref } from './summary-links.ts';

	let {
		counts,
		theme,
		palette
	}: {
		counts: Record<AssessmentOption, number>;
		theme: DashboardTheme;
		palette: 'default' | 'colorblind';
	} = $props();

	const band = $derived(supportBand(counts));
</script>

<!-- A standing has one link and one Tab stop. Its proportional slice sits above
     the label, which stays usable even when the slice is just a pixel wide. -->
<div class="distribution min-w-0">
	<div
		class="assessment-list grid gap-x-2"
		style:--total={band.total}
		style:--parts={band.parts.length}
	>
		{#each band.parts as { option, count, start }, index (option)}
			{@const standing = count === 1 ? assessmentLabel(option) : assessmentGroupLabel(option)}
			<a
				href={segmentHref(undefined, option)}
				aria-label={m.overview_segment_link_all({ count, standing })}
				data-segment={option}
				style:--seg={segmentFill(option, theme, palette)}
				class="standing flex min-h-tap min-w-0 items-center gap-1 rounded-control text-[0.8125rem] leading-4 text-ink-2 focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none lg:min-h-6"
			>
				<span
					class="seg flex items-center justify-center font-mono font-bold tabular-nums {toneClass(
						segmentLabelTone(option),
						'text-ink'
					)}"
					aria-hidden="true"
					style:--start={start}
					style:--count={count}
					style:--index={index}
				>
					{#if showsSegmentCount(count, band.total)}
						<span class="seg-count" data-digits={String(count).length}>{count}</span>
					{/if}
				</span>
				<span aria-hidden="true" class="size-2 shrink-0 rounded-full bg-(--seg)"></span>
				<span class="font-semibold text-ink tabular-nums">{count}</span>
				<span data-assessment-label>{standing}</span>
			</a>
		{/each}
	</div>
</div>

<style>
	.distribution {
		container: distribution / inline-size;
	}
	.assessment-list {
		--columns: 3;
		--gap: 0.125rem;
		--bar-height: 2rem;
		--unit: calc((100% - (var(--parts) - 1) * var(--gap)) / var(--total));
		position: relative;
		padding-top: calc(var(--bar-height) + 0.375rem);
		grid-template-columns: repeat(min(var(--parts), var(--columns)), minmax(0, 1fr));
	}
	.seg {
		position: absolute;
		top: 0;
		inset-inline-start: calc(var(--start) * var(--unit) + var(--index) * var(--gap));
		width: calc(var(--count) * var(--unit));
		height: var(--bar-height);
		background-color: var(--seg);
		font-size: max(1.25rem, 19px);
		container: slice / inline-size;
	}
	.standing:first-child .seg {
		border-radius: 3px 0 0 3px;
	}
	.standing:last-child .seg {
		border-start-end-radius: 3px;
		border-end-end-radius: 3px;
	}
	.standing:is(:hover, :focus-visible) [data-assessment-label] {
		text-decoration: underline;
		text-underline-offset: 0.125rem;
	}
	.standing:is(:hover, :focus-visible) .seg {
		outline: 2px solid var(--ink);
		outline-offset: -2px;
	}
	[data-assessment-label] {
		overflow-wrap: anywhere;
	}
	/* The full count is always in the key. Only print it on the slice when
       the digits fit at their high-contrast, bold display size. */
	@container slice (width < 1rem) {
		.seg-count {
			display: none;
		}
	}
	@container slice (width < 1.85rem) {
		.seg-count:not([data-digits='1']) {
			display: none;
		}
	}
	@container slice (width < 2.625rem) {
		.seg-count:not([data-digits='1'], [data-digits='2']) {
			display: none;
		}
	}
	@container slice (width < 3.5rem) {
		.seg-count:not([data-digits='1'], [data-digits='2'], [data-digits='3']) {
			display: none;
		}
	}
	@container distribution (width < 25rem) {
		.standing {
			font-size: 0.75rem;
		}
	}
	@container distribution (width < 21rem) {
		.assessment-list {
			--columns: 2;
		}
	}
	@container distribution (width >= 44rem) {
		.assessment-list {
			--columns: 6;
		}
	}
	@container distribution (width < 14rem) {
		.assessment-list {
			--columns: 1;
		}
	}
</style>
