<script lang="ts">
	/**
	 * Forwarding wrapper around the shared `MenuSearch` for Workers bulk-bar menus.
	 */
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SharedMenuSearch from '#lib/shared/ui/menu-search.svelte';

	let { label, value = $bindable() }: { label: string; value: string } = $props();
</script>

<DropdownMenu.Group class="sticky top-0 z-10 bg-panel">
	<SharedMenuSearch {label} bind:value clearLabel={m.workers_clear_search()} stopTypeahead />
</DropdownMenu.Group>
