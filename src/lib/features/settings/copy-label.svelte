<script lang="ts">
	import Check from '@lucide/svelte/icons/check';
	import Copy from '@lucide/svelte/icons/copy';
	import { m } from '#lib/paraglide/messages.js';
	let {
		copied,
		label,
		copiedLabel = m.settings_copied()
	}: { copied: boolean; label: string; copiedLabel?: string } = $props();
</script>

<span class="inline-grid size-4 shrink-0 place-items-center" aria-hidden="true">
	{#if copied}
		<Check class="size-4 text-state-success" />
	{:else}
		<Copy class="size-4" />
	{/if}
</span>
<span>{label}</span>
<span class="sr-only" role="status" aria-live="polite">{copied ? copiedLabel : ''}</span>
