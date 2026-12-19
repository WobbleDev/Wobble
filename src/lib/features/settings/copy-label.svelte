<script lang="ts">
	import Check from '@lucide/svelte/icons/check';
	import Copy from '@lucide/svelte/icons/copy';
	import { m } from '#lib/paraglide/messages.js';
	let { copied, label }: { copied: boolean; label: string } = $props();
</script>

{#if copied}<Check aria-hidden="true" class="size-4" />{:else}<Copy
		aria-hidden="true"
		class="size-4"
	/>{/if}
<span class="inline-grid items-center" aria-live="polite">
	<span class="col-start-1 row-start-1" class:invisible={copied} aria-hidden={copied}>{label}</span>
	<span class="col-start-1 row-start-1" class:invisible={!copied} aria-hidden={!copied}
		>{m.settings_copied()}</span
	>
</span>
