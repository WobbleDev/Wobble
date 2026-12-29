<script lang="ts">
	import { menuScrollBody, menuChoiceRow } from '#lib/features/workers/data-table/menu-styles.ts';
	import { menuHeader, menuTitle } from '#lib/shared/ui/menu-styles.ts';
	/**
	 * The desktop Columns control, at the right of the toolbar: a tick-list
	 * (as the filter dropdowns) of the optional columns. Below `lg` the same toggles sit in the Filters sheet
	 * and this button is hidden.
	 */
	import type { Table } from '@tanstack/svelte-table';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import type { DataTableFeatures } from '../features.ts';
	import { m } from '#lib/paraglide/messages.js';

	type Props = {
		table: Table<DataTableFeatures, Worker>;
		visibilityOptions: readonly { id: string; label: string }[];
	};

	let { table, visibilityOptions }: Props = $props();
</script>

<DropdownMenu.Root>
	<DropdownMenu.Trigger>
		{#snippet child({ props })}
			<Button
				{...props}
				variant="outline"
				size="sm"
				tapTarget="wideCompact"
				class="hidden shrink-0 md:inline-flex"
			>
				{m.workers_column_columns()}
			</Button>
		{/snippet}
	</DropdownMenu.Trigger>
	<DropdownMenu.Content
		align="end"
		class="grid max-h-[min(32rem,70vh)] w-[min(20rem,calc(100vw-24px))] grid-rows-[auto_minmax(0,1fr)] overflow-hidden p-0"
	>
		<div class={menuHeader}>
			<span class={menuTitle}>{m.workers_column_columns()}</span>
		</div>
		<div class={menuScrollBody}>
			<DropdownMenu.Group aria-label={m.workers_column_columns()}>
				{#each visibilityOptions as option (option.id)}
					{@const column = table.getColumn(option.id)}
					{#if column}
						<DropdownMenu.CheckboxItem
							class={menuChoiceRow}
							checked={column.getIsVisible()}
							onCheckedChange={(checked) => column.toggleVisibility(checked === true)}
							closeOnSelect={false}
						>
							<span class="min-w-0 flex-1 truncate">{option.label}</span>
						</DropdownMenu.CheckboxItem>
					{/if}
				{/each}
			</DropdownMenu.Group>
		</div>
	</DropdownMenu.Content>
</DropdownMenu.Root>
