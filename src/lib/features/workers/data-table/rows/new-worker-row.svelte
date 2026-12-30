<script lang="ts">
	/** The unnamed placeholder row shown while a New Worker is being named. */
	import type { Column } from '@tanstack/svelte-table';
	import * as Table from '#lib/components/ui/table/index.ts';
	import { cn } from '#lib/utils.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import type { DataTableFeatures } from '../features.ts';
	import { columnStyle, pinClass, workersRowClass } from '../columns/columns.ts';

	let { columns, grid = false }: { columns: Column<DataTableFeatures, Worker>[]; grid?: boolean } =
		$props();
</script>

<Table.Row data-testid="new-worker-row" aria-current="true" class={workersRowClass}>
	{#each columns as column (column.id)}
		{@const meta = column.columnDef.meta}
		<Table.Cell
			role={grid ? 'gridcell' : undefined}
			data-column-id={column.id}
			data-workers-mobile-width={meta?.mobileWidth ? '' : undefined}
			data-pin={meta?.pin}
			style={columnStyle(meta)}
			class={cn(meta?.widthClass, pinClass(meta))}
		>
			{#if column.id === 'name'}
				<span class="block leading-tight wrap-anywhere whitespace-normal text-ink-3">
					{m.workers_unnamed_worker()}
				</span>
			{/if}
		</Table.Cell>
	{/each}
</Table.Row>
