<script lang="ts">
	/** The Workers table's header row: sort, drag to reorder, and the resize handle. */
	import { type Table as DataTableModel, FlexRender } from '@tanstack/svelte-table';
	import * as Table from '#lib/components/ui/table/index.ts';
	import { cn } from '#lib/utils.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import type { DataTableFeatures } from '../features.ts';
	import { columnStyle, pinClass } from './columns.ts';
	import type { createWorkersColumnOrder } from './order-state.svelte.ts';
	import type { createColumnResize } from './column-resize.svelte.ts';

	type Props = {
		table: DataTableModel<DataTableFeatures, Worker>;
		columnOrder: ReturnType<typeof createWorkersColumnOrder>;
		resize: ReturnType<typeof createColumnResize>;
		isMobile: boolean;
	};

	let { table, columnOrder, resize, isMobile }: Props = $props();
</script>

<Table.Header class="sticky top-0 z-20 bg-toolbar">
	{#each table.getHeaderGroups() as headerGroup (headerGroup.id)}
		<Table.Row aria-rowindex={isMobile ? undefined : 1}>
			{#each headerGroup.headers as header (header.id)}
				{@const sorted = header.column.getIsSorted()}
				{@const id = header.column.id}
				{@const width = resize.sizes?.widths[id]}
				{@const meta = header.column.columnDef.meta}
				<Table.Head
					colspan={header.colSpan}
					data-column-id={id}
					data-resize-min={meta?.minWidth}
					data-workers-mobile-width={meta?.mobileWidth ? '' : undefined}
					draggable={!resize.active && columnOrder.isMovableColumn(header.column.id)
						? 'true'
						: undefined}
					data-dragging={columnOrder.draggingColumnId === header.column.id || undefined}
					data-drop-target={columnOrder.dropTargetColumnId === header.column.id || undefined}
					ondragstart={(event: DragEvent) => columnOrder.onHeaderDragStart(event, header.column.id)}
					ondragover={(event: DragEvent) => columnOrder.onHeaderDragOver(event, header.column.id)}
					ondragleave={() => columnOrder.onHeaderDragLeave(header.column.id)}
					ondrop={(event: DragEvent) => columnOrder.onHeaderDrop(event, header.column.id)}
					ondragend={columnOrder.clearColumnDrag}
					onkeydown={(event: KeyboardEvent) => columnOrder.onHeaderKeydown(event, header.column.id)}
					data-pin={meta?.pin}
					style={width ? `${columnStyle(meta) ?? ''}width:${width}px;` : columnStyle(meta)}
					aria-sort={!header.column.getCanSort()
						? undefined
						: sorted === 'asc'
							? 'ascending'
							: sorted === 'desc'
								? 'descending'
								: 'none'}
					class={cn(
						// A column header is a column label, so it takes the
						// label role's step. The vendored head reaches for
						// `text-2xs`, one step down, which would leave a fixed
						// header smaller than the sortable one beside it.
						'label',
						!meta?.pin && 'relative',
						meta?.widthClass,
						pinClass(meta),
						header.column.id === 'selection' && 'py-1 lg:py-2',
						header.column.id === 'name' && 'overflow-hidden',
						header.column.id === 'assessment' && 'whitespace-normal',
						columnOrder.draggingColumnId === header.column.id && 'opacity-50',
						columnOrder.dropTargetColumnId === header.column.id &&
							'shadow-[inset_2px_0_0_var(--action)]'
					)}
				>
					{#if !header.isPlaceholder}
						<FlexRender {header} />
					{/if}
					{#if !isMobile && id !== 'selection'}
						<!-- Kept raw: this narrow handle lives inside the heading's trailing padding. -->
						<button
							type="button"
							class="resize-handle"
							tabindex={id === 'name' ? 0 : -1}
							aria-label={m.workers_resize_column({ column: meta?.label ?? id })}
							title={m.workers_resize_hint()}
							aria-keyshortcuts="ArrowLeft ArrowRight Shift+ArrowLeft Shift+ArrowRight Home"
							data-resizing={resize.active === id}
							onpointerdown={(event) => {
								if (event.button !== 0 || !event.isPrimary) return;
								event.preventDefault();
								event.currentTarget.focus({ preventScroll: true });
								event.currentTarget.setPointerCapture(event.pointerId);
								resize.begin(id, event.clientX);
							}}
							onpointermove={(event) => {
								if (resize.active === id) resize.move(event.clientX);
							}}
							onpointerup={() => resize.finish()}
							onpointercancel={() => resize.finish(true)}
							onlostpointercapture={() => resize.finish(true)}
							onkeydown={(event) => resize.keydown(event, id)}
							onclick={(event) => {
								if (event.detail === 0 || event.detail === 2) resize.reset();
							}}
						></button>
					{/if}
				</Table.Head>
			{/each}
		</Table.Row>
	{/each}
</Table.Header>

<style>
	.resize-handle {
		position: absolute;
		inset-block: 0;
		inset-inline-end: 0;
		width: 0.5rem;
		cursor: col-resize;
		touch-action: none;
	}
	.resize-handle::after {
		content: '';
		position: absolute;
		inset: 24% 0 24% auto;
		width: 1px;
		background: var(--rule);
		transition: background-color var(--motion-fast);
	}
	.resize-handle:is(:hover, :focus-visible, [data-resizing='true'])::after {
		background: var(--ink);
		width: 2px;
	}
	.resize-handle:focus-visible {
		outline: 2px solid var(--focus);
		outline-offset: -2px;
	}
</style>
