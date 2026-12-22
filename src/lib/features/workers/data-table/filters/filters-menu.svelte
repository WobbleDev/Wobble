<script lang="ts">
	/**
	 * The desktop toolbar Filters menu: one submenu per filter group (Languages,
	 * Assessment, Agitations, every Attribute). It reads and writes the same column
	 * filter state as the column header menus, so the two stay in step.
	 */
	import FunnelIcon from '@lucide/svelte/icons/funnel';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import type { OptionChoice } from '../../answers.ts';
	import { m } from '#lib/paraglide/messages.js';
	import DataTableFilterOptionItems from './filter-option-items.svelte';

	type FilterGroup = {
		id: string;
		label: string;
		options: readonly OptionChoice[];
		/** An Assessment group names each option with its colour dot. */
		assessment?: boolean;
	};

	type Props = {
		groups: readonly FilterGroup[];
		readFilterValues: (columnId: string) => string[];
		toggleFilter: (columnId: string, option: string, checked: boolean) => void;
		/** How many conditions are chosen across every group. */
		activeCount: number;
		clearAllFilters: () => void;
	};

	let { groups, readFilterValues, toggleFilter, activeCount, clearAllFilters }: Props = $props();
</script>

<DropdownMenu.Root>
	<DropdownMenu.Trigger>
		{#snippet child({ props })}
			<Button
				{...props}
				variant="outline"
				size="sm"
				aria-label={m.workers_filter_menu_aria({ count: activeCount })}
				class="min-h-tap gap-1.5 lg:min-h-8"
			>
				<FunnelIcon class="size-3" />
				{m.workers_filters()}
				{#if activeCount}
					<Badge variant="secondary" class="num">{activeCount}</Badge>
				{/if}
			</Button>
		{/snippet}
	</DropdownMenu.Trigger>
	<DropdownMenu.Content
		align="end"
		class="grid max-h-[min(32rem,70vh)] w-[min(20rem,calc(100vw-24px))] grid-rows-[auto_minmax(0,1fr)_auto] overflow-hidden p-0"
	>
		<div class="flex min-h-9 items-center border-b border-rule px-3 py-1.5">
			<span class="text-sm font-semibold text-ink">{m.workers_filters()}</span>
		</div>
		<div class="min-h-0 overflow-y-auto overscroll-contain">
			{#each groups as group (group.id)}
				{@const selected = readFilterValues(group.id)}
				<DropdownMenu.Sub>
					<DropdownMenu.SubTrigger class="min-h-8 gap-2 [@media(pointer:coarse)]:min-h-11">
						<span class="min-w-0 flex-1 truncate">{group.label}</span>
						{#if selected.length}
							<Badge variant="secondary" class="num ml-auto shrink-0">{selected.length}</Badge>
						{/if}
					</DropdownMenu.SubTrigger>
					<DropdownMenu.SubContent class="w-[min(20rem,calc(100vw-24px))]">
						{#if group.options.length === 0}
							<div class="grid gap-0.5 px-3 py-2">
								<p class="text-sm text-muted-foreground">{m.workers_filter_nothing_set_up()}</p>
								<p class="text-sm text-muted-foreground">
									{m.workers_filter_add_in_configuration({ label: group.label })}
								</p>
							</div>
						{:else}
							<DropdownMenu.Group>
								<DataTableFilterOptionItems
									options={group.options}
									{selected}
									onToggle={(value, checked) => toggleFilter(group.id, value, checked)}
									assessment={group.assessment}
								/>
							</DropdownMenu.Group>
						{/if}
					</DropdownMenu.SubContent>
				</DropdownMenu.Sub>
			{/each}
		</div>
		{#if activeCount > 0}
			<div class="border-t border-rule p-2">
				<Button
					variant="outline"
					size="sm"
					class="min-h-8 w-full justify-center [@media(pointer:coarse)]:min-h-11"
					onclick={clearAllFilters}
				>
					{m.workers_clear_filters()}
				</Button>
			</div>
		{/if}
	</DropdownMenu.Content>
</DropdownMenu.Root>
