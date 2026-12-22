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
			class="min-w-0 text-[1.25rem] leading-tight font-semibold [overflow-wrap:anywhere] text-ink"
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
	<div class="flex flex-wrap items-start gap-x-2 gap-y-1">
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
	<div class="flex min-w-0 items-start justify-between gap-2">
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
