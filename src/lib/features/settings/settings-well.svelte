<script lang="ts">
	import { sectionSurface } from '#lib/shared/ui/section-card.svelte';
	import type { Snippet } from 'svelte';

	/*
	 * One section of the Settings pad. The same recessed well the real
	 * page uses; rows inside it are separated by rules, so a section with five
	 * settings reads as one thing with five lines, not five cards.
	 */
	let {
		id,
		title,
		description,
		children
	}: { id: string; title: string; description?: string; children: Snippet } = $props();
</script>

<section
	{id}
	data-well
	class:danger={id === 'reset'}
	class:unavailable={id === 'unavailable'}
	aria-labelledby="{id}-heading"
	class={sectionSurface({ spacing: 'rows', class: 'min-w-0 scroll-mt-16 lg:scroll-mt-6' })}
>
	<header class="grid gap-1 rounded-t-surface px-6 pt-5 pb-4 shadow-[inset_0_1px_var(--ink)]">
		<h2 id="{id}-heading" class="section-title">{title}</h2>
		{#if description}
			<p class="max-w-prose text-sm text-ink-3">{description}</p>
		{/if}
	</header>
	{@render children()}
</section>

<style>
	.unavailable {
		background: transparent;
		box-shadow: none;
		border: 1px solid var(--rule-strong);
	}
	.unavailable h2 {
		color: var(--ink-3);
		font-size: var(--text-sm);
	}
	.danger {
		margin-top: 0.75rem;
		border: 1px solid color-mix(in oklab, var(--state-error) 38%, var(--rule));
	}
</style>
