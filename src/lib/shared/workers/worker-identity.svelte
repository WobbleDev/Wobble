<script lang="ts">
	/**
	 * Presentation-only worker identity frame: name and Assessment row with slots
	 * for existing editing controls. Shared by the Workers record panel and the
	 * read-only Mapping dossier without importing any edit model.
	 */
	import type { Snippet } from 'svelte';
	import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { assessmentColorFor } from './assessment.ts';

	type Props = {
		name: string;
		assessment: AssessmentOption;
		/** Optional editing control slot replacing the read-only name heading. */
		nameSlot?: Snippet;
		/** Optional editing control slot replacing the read-only Assessment row. */
		assessmentSlot?: Snippet;
		/** Optional trailing actions aligned with the identity header. */
		actions?: Snippet;
		/** Use the wrapping record-panel layout with Assessment full-width underneath. */
		wrapActions?: boolean;
	};

	let {
		name,
		assessment,
		nameSlot,
		assessmentSlot,
		actions,
		wrapActions = false
	}: Props = $props();
</script>

{#snippet nameContent()}
	{#if nameSlot}
		{@render nameSlot()}
	{:else}
		<h2
			class="min-w-0 text-[1.25rem] leading-tight font-[650] tracking-headline [overflow-wrap:anywhere] text-ink"
		>
			{name}
		</h2>
	{/if}
{/snippet}

{#snippet assessmentContent()}
	{#if assessmentSlot}
		{@render assessmentSlot()}
	{:else}
		<div class="flex min-w-0 items-center gap-[6px] text-sm text-ink-2">
			<SwatchDot color={assessmentColorFor(assessment)} />
			<span class="min-w-0 [overflow-wrap:anywhere]">{assessmentLabel(assessment)}</span>
		</div>
	{/if}
{/snippet}

{#if wrapActions}
	<div
		class="identity-heading -mx-4 -mt-3 flex flex-wrap items-center gap-x-1 gap-y-1 px-4 pt-1.5 pb-1.5 lg:gap-x-2"
	>
		<div class="min-w-[10rem] flex-1">
			{@render nameContent()}
		</div>
		{#if actions}
			{@render actions()}
		{/if}
	</div>
	<div class="mt-0.5 px-2 text-sm">
		{@render assessmentContent()}
	</div>
{:else}
	<div
		class="identity-heading -mx-4 -mt-4 -mb-1 flex min-w-0 items-start justify-between gap-2 px-4 pt-3 pb-2"
	>
		<div class="flex min-w-0 flex-1 flex-col gap-[6px]">
			{@render nameContent()}
			{@render assessmentContent()}
		</div>
		{#if actions}
			<div class="flex shrink-0 items-center gap-1">
				{@render actions()}
			</div>
		{/if}
	</div>
{/if}

<style>
	/* Invert only the existing title and its controls. Popover editors
	   render into a portal and keep the normal form colours. */
	.identity-heading {
		background-color: var(--action);
		color: var(--on-action);
		--ink: var(--on-action);
		--ink-2: var(--on-action);
		--ink-3: var(--on-action);
		--hover: var(--action-hover);
		--focus: var(--on-action);
		/* Reverse Assessment marks so they keep >= 3:1 against the solid --action fill. */
		--assess-unassessed: #9e9e9e;
		--assess-leader: #3be59d;
		--assess-activist: #71aaff;
		--assess-supporter: #db90ec;
		--assess-disengaged: #ffbb49;
		--assess-hostile: #ff646f;
	}
	:global(html[data-assessment-palette='colorblind']) .identity-heading {
		--assess-unassessed: #9aa3b0;
		--assess-leader: #9ec5f4;
		--assess-activist: #5d9fe6;
		--assess-supporter: #2f6fc0;
		--assess-disengaged: #b0a294;
		--assess-hostile: #ef6b6a;
	}
	:global(.dark) .identity-heading {
		--assess-unassessed: #6b6b6b;
		--assess-leader: #008750;
		--assess-activist: #2364d2;
		--assess-supporter: #9b49b0;
		--assess-disengaged: #a65e00;
		--assess-hostile: #c9243a;
	}
	:global(.dark[data-assessment-palette='colorblind']) .identity-heading {
		--assess-unassessed: #6e7178;
		--assess-leader: #104281;
		--assess-activist: #2a78d6;
		--assess-supporter: #528ad0;
		--assess-disengaged: #75726a;
		--assess-hostile: #d43838;
	}
</style>
