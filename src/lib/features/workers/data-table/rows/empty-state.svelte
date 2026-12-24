<script lang="ts">
	/** What the table says with no rows: no Workers yet, or none that match the filters. */
	import { Button } from '#lib/components/ui/button/index.ts';
	import { formatList } from '#lib/i18n/format.ts';
	import { m } from '#lib/paraglide/messages.js';

	type Props = {
		/** Every Worker in the Worksite, filtered out or not. */
		workerCount: number;
		activeFilterNames: string[];
		nameSearchActive: boolean;
		onAddFirst: () => void;
		onClearSearch: () => void;
		onClearFilters: () => void;
	};

	let {
		workerCount,
		activeFilterNames,
		nameSearchActive,
		onAddFirst,
		onClearSearch: clearSearch,
		onClearFilters: clearFilters
	}: Props = $props();
</script>

<div class="mx-auto flex max-w-prose flex-col items-center gap-1 text-center">
	{#if workerCount === 0}
		<p class="text-sm font-medium">{m.workers_empty_title()}</p>
		<p class="text-sm text-muted-foreground">{m.workers_empty_body()}</p>
		<Button class="mt-2 min-h-tap lg:min-h-8" data-add-first-worker onclick={() => onAddFirst()}>
			{m.workers_add_first_worker()}
		</Button>
	{:else}
		<p class="text-sm font-medium">
			{m.workers_no_match({
				filters: formatList(activeFilterNames)
			})}
		</p>
		<p class="text-sm text-muted-foreground">
			{m.workers_clear_filters_hint({ count: workerCount })}
		</p>
		<div class="mt-2 flex flex-wrap justify-center gap-2">
			{#if nameSearchActive}
				<Button variant="outline" class="min-h-tap lg:min-h-8" onclick={clearSearch}>
					{m.workers_clear_search()}
				</Button>
			{/if}
			<Button variant="outline" class="min-h-tap lg:min-h-8" onclick={clearFilters}>
				{m.workers_clear_filters()}
			</Button>
		</div>
	{/if}
</div>
