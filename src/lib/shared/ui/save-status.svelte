<script lang="ts">
	import Check from '@lucide/svelte/icons/check';
	import Pencil from '@lucide/svelte/icons/pencil';
	import Save from '@lucide/svelte/icons/save';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import type { Snippet } from 'svelte';

	const indicators = { unsaved: Pencil, saving: Save, saved: Check, failed: TriangleAlert };
	let { state, children }: { state: keyof typeof indicators; children: Snippet } = $props();
	const Icon = $derived(indicators[state]);
</script>

<span
	data-save-state={state}
	class="inline-flex min-h-5 items-center gap-1.5 align-middle leading-5 font-medium text-ink-2 data-[save-state=failed]:text-state-error"
>
	<Icon
		aria-hidden="true"
		class={state === 'saved' ? 'size-4 shrink-0 text-state-success' : 'size-4 shrink-0'}
	/>
	{@render children()}
</span>
