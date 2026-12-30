<script lang="ts">
	import { workspaceSurface } from '#lib/shared/ui/panel-styles.ts';
	import type { EditNumber } from '#lib/client/call.ts';
	/**
	 * The Workers table grid itself: the table, its filter bar, and the record panel (a rail on
	 * desktop, a sheet below it) opened from a row.
	 */
	import { tick, untrack } from 'svelte';
	import { reducedMotion as motionIsReduced } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS, transitionParams } from '#lib/shell/motion-tokens.ts';
	import { type ColumnDef, createTable } from '@tanstack/svelte-table';
	import { IsMobile } from '#lib/hooks/is-mobile.svelte.ts';
	import { cn } from '#lib/utils.ts';
	import * as Table from '#lib/components/ui/table/index.ts';
	import { features, type DataTableEditReport, type DataTableFeatures } from './features.ts';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import type { PersonPartition } from '#lib/shared/workers/person-state.svelte.ts';
	import { createRecordCohort } from './record/record-cohort.svelte.ts';
	import { createPanelNavigation } from './record/panel-navigation.svelte.ts';
	import { filterParamsKey } from './filters/url-filters.svelte.ts';
	import DataTableRow from './rows/row.svelte';
	import { createNewWorker } from './rows/new-worker.svelte.ts';
	import RecordCard, { type RecordActions } from './record/record-card.svelte';
	import HeaderRow from './columns/header-row.svelte';
	import EmptyState from './rows/empty-state.svelte';
	import NewWorkerRow from './rows/new-worker-row.svelte';
	import ShortcutHints from './shortcut-hints.svelte';
	import { createConfirmEdits } from './rows/confirm-edits.ts';
	import DataTableFilterBar from './filters/filter-bar.svelte';
	import DataTableVirtualSpacer from './rows/virtual-spacer.svelte';
	import DataTableBulkBar from './bulk-actions/bulk-bar.svelte';
	import { singleEditUndo } from './bulk-actions/bulk-actions.ts';
	import { createWorkersSelection } from './selection/selection.svelte.ts';
	import { createWorkersColumnOrder } from './columns/order-state.svelte.ts';
	import { createColumnResize, measureColumns } from './columns/column-resize.svelte.ts';
	import { createWorkersColumnFit } from './columns/column-fit.svelte.ts';
	import { createWorkersUrlFilters } from './filters/url-filters.svelte.ts';
	import { createWorkersKeyboard } from './keyboard/keyboard.svelte.ts';
	import { createCohortRebuild } from './record/cohort-rebuild.svelte.ts';
	import { createGridFocusReturn } from './keyboard/grid-focus-return.ts';
	import SaveStatus from '#lib/shared/ui/save-status.svelte';
	import { createRecordOrigin } from '../record-panel/record-origin.svelte.ts';
	import StatusLine from '#lib/features/workers/status-line.svelte';
	import { getWorkerEdits } from '../worker-edits.ts';
	import { getEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import {
		createDataTableVirtualizer,
		type DataTableRenderItem
	} from './rows/virtualizer.svelte.ts';
	import { nameColumnRem, WIDE_ATTRIBUTES_MIN } from './columns/workers-table-width.ts';
	import { createSavedViews, storedViews } from '#lib/features/saved-views/saved-views.svelte.ts';
	import SavedViewReviewDialog from '#lib/features/saved-views/saved-view-review-dialog.svelte';
	import { applyTableView, captureTableView, tableViewPort } from './views/table-view.ts';
	import type {
		Agitation,
		Language,
		WorkerAttributeValues,
		Worker,
		WorkerAttributeDefinition
	} from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';

	type DataTableProps = RecordActions & {
		columns: ColumnDef<DataTableFeatures, Worker>[];
		data: Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		agitations: readonly Agitation[];
		languages: readonly Language[];
		/** Creates a Worker with the Attributes chosen in the New Worker panel. */
		onCreateWorker: (
			name: string,
			attributes: WorkerAttributeValues
		) => Promise<{ worker: Worker; edit: EditNumber }>;
		initialFilters?: { id: string; value: unknown }[];
		/** The private person-specific partition of the active Worksite: the open record lives here. */
		person: PersonPartition;
	};

	let {
		data,
		columns,
		attributes,
		agitations,
		languages,
		onCreateWorker,
		initialFilters = [],
		person,
		...recordActions
	}: DataTableProps = $props();
	let scrollViewport = $state<HTMLElement | null>(null);
	/** Pending bulk batch failure surfaced in the table footer so the toolbar never shifts. */
	let bulkErrorMessage = $state<string | null>(null);
	/** The view's one status line; this table reports into it like every edit path. */
	const editModel = getEditModel();
	const edits = getWorkerEdits();
	/** Captures the originating row center for the desktop record panel opening motion (5.01). */
	const recordOrigin = createRecordOrigin();

	function reportEdit(report: DataTableEditReport) {
		editModel.report(report);
	}

	// The header checkbox governs the rows the filters match, so the selection
	// follows the filtered row model — not the data prop, and not the mounted rows.
	const selection = createWorkersSelection(
		() => data,
		() => editModel.flushDrafts()
	);

	const table = createTable({
		features,
		enableSortingRemoval: false,
		get data() {
			return data;
		},
		get columns() {
			return columns;
		},
		get meta() {
			return {
				updateAttribute: recordActions.onUpdateAttribute,
				setAssessment: edits.setAssessment,
				updateLanguages: recordActions.onUpdateLanguages,
				reportEdit,
				reportFailure: (message: string) => editModel.fail(message),
				refresh: recordActions.onRefresh,
				selection
			};
		},
		// Rows keyed by Worker identity, so a lookup by id points at the same
		// Worker through a sort, a filter and a reload.
		getRowId: (row) => row.id,
		// Initial state on purpose: later navigation re-mounts this surface.
		initialState: {
			sorting: [{ id: 'name', desc: false }],
			// The Agitation facet is a filter, not a column: it never shows in the grid.
			columnVisibility: { agitations: false },
			columnFilters: untrack(() =>
				initialFilters.map((filter) => ({ id: filter.id, value: filter.value }))
			)
		}
	});

	// Every filter change re-scopes the header checkbox to the new match set.
	$effect(() => {
		selection.setMatchingIds(table.getFilteredRowModel().rows.map((row) => row.original.id));
	});

	$effect(() => {
		selection.setVisibleIds(rows.map((row) => row.original.id));
	});

	/**
	 * The grid's active cell: a (Worker id, column id) pair held beside the
	 * table like the selection, so sort, filter and virtualization cannot drop it.
	 * Null until a cell is used; the first visible row's Name cell is active then.
	 */
	let activeCell = $state<{ workerId: string; columnId: string } | null>(null);
	/** The cell that takes focus on Tab: the pair, or the first visible row if its Worker is filtered out. */
	const effectiveActive = $derived.by(() => {
		const first = rows[0];
		if (!first) return null;
		const columnIds = table.getVisibleLeafColumns().map((column) => column.id);
		const wanted = activeCell?.columnId ?? 'name';
		const columnId = columnIds.includes(wanted) ? wanted : (columnIds[0] ?? 'name');
		const workerId =
			activeCell && rows.some((row) => row.id === activeCell!.workerId)
				? activeCell.workerId
				: first.id;
		return { workerId, columnId };
	});

	function activateCell(workerId: string, columnId: string) {
		activeCell = { workerId, columnId };
	}

	/** Column order, changed by dragging a header or Alt+Arrow on a focused one. */
	const columnOrder = createWorkersColumnOrder({
		allColumnIds: () => table.getAllLeafColumns().map((column) => column.id),
		visibleColumnIds: () => table.getVisibleLeafColumns().map((column) => column.id),
		setColumnOrder: (order) => table.setColumnOrder(order),
		columnLabel: (columnId) => table.getColumn(columnId)?.columnDef.meta?.label,
		viewport: () => scrollViewport
	});

	/**
	 * Saved Workers views. A view opens as an editable copy: its filters ride the address
	 * through the filter state below, while sort, columns and order are set here directly
	 * and so reset to the table's defaults on reload. The Name search is never part of one.
	 */
	const savedViews = createSavedViews({
		kind: 'workers',
		api: storedViews,
		vocabulary: () => ({ attributes, languages, agitations }),
		capture: () => captureTableView(tableViewPort(table), { attributes, languages, agitations }),
		apply: (snapshot) =>
			applyTableView(tableViewPort(table), snapshot, { attributes, languages, agitations })
	});

	/** Arrow movement, focus and Shift ranges across the rows. */
	const keyboard = createWorkersKeyboard({
		rowIds: () => rows.map((row) => row.id),
		viewport: () => scrollViewport,
		scrollToRow: (index) => virtualization.scrollToIndex(index),
		flushDrafts: () => editModel.flushDrafts(),
		selection,
		creating: () => newWorker.open,
		isGrid: () => !mobileViewport.current,
		currentColumnId: () => effectiveActive?.columnId ?? 'name',
		select: (workerId) => {
			person.workersSelectedId = workerId;
			record.capture({ workerId, columnId: effectiveActive?.columnId ?? 'name' });
		},
		activate: activateCell
	});

	/** Space on a row: flips its checkbox through the same first-check gate as a click. */
	function onToggleRow(workerId: string, checked: boolean) {
		if (keyboard.endRange()) return;
		void selection.toggle(workerId, checked);
	}

	/** Esc on the table, when no field or dialog took it: clear the checked rows, else close the open Worker. */
	function onViewportKeydown(event: KeyboardEvent) {
		if (event.key !== 'Escape' || event.defaultPrevented) return;
		const target = event.target;
		if (target instanceof HTMLInputElement && target.type !== 'checkbox') return;
		keyboard.endRange();
		if (selection.count > 0) selection.clear();
		else if (person.workersSelectedId !== null) panel.closeRecordPanel();
		else return;
		event.preventDefault();
	}

	/** Where focus lands when the control that held it is removed by its own action. */
	const gridFocus = createGridFocusReturn({
		viewport: () => scrollViewport,
		rows: () => rows,
		activeCell: () => effectiveActive,
		isMobile: () => mobileViewport.current,
		focusCell: (workerId, columnId) => keyboard.focusCell(workerId, columnId)
	});

	type TableRow = ReturnType<typeof table.getRowModel>['rows'][number];
	const mobileViewport = new IsMobile();
	const reducedMotion = $derived(motionIsReduced());
	// opacity stays 1: fly's default fade-in leaves the translucent glass see-through, so the
	// Workers table shows through the card while it travels, and the backdrop blur pops at the end.
	// x: '100%' resolves against the card's own border-box width (21rem at any root text size).
	const cardMotion = $derived({
		x: '100%',
		opacity: 1,
		...transitionParams(MOTION_MS.base, reducedMotion)
	});
	const tableColspan = $derived(table.getVisibleLeafColumns().length);

	const nameRem = $derived(nameColumnRem(data.map((worker) => worker.name)));

	/** Overflow cues and the shrink factor that fits the columns to the frame. */
	const columnFit = createWorkersColumnFit({
		viewport: () => scrollViewport,
		columns: () =>
			table.getVisibleLeafColumns().map((column) => ({
				id: column.id,
				width: column.columnDef.meta?.width,
				minWidth: column.columnDef.meta?.minWidth,
				grow: column.columnDef.meta?.grow
			})),
		nameRem: () => nameRem
	});

	const resize = createColumnResize({ measure: (id) => measureColumns(scrollViewport, id) });
	let frameWidth = $state(0);
	const layoutKey = $derived(
		JSON.stringify(
			table
				.getVisibleLeafColumns()
				.map((column) => [column.id, column.columnDef.meta?.width, column.columnDef.meta?.minWidth])
		)
	);
	$effect(() => {
		void layoutKey;
		void frameWidth;
		void mobileViewport.current;
		resize.reset();
	});

	const rows = $derived(table.getRowModel().rows);

	/**
	 * Selection (rail on desktop, sheet below it): one Worker, view-owned, separate from the bulk-edit
	 * checkboxes. The selected record is read back out of the row model — never
	 * a cached Worker — so a row that leaves the model (filter, delete) stops
	 * resolving and the panel empties with it.
	 */
	/**
	 * New Worker in progress: a placeholder row that exists only here until a name is
	 * committed. `person.workersSelectedId` is left alone while it is open, so cancelling
	 * simply closes it and the previous selection is still there.
	 */
	const newWorker = createNewWorker({
		flushDrafts: () => editModel.flushDrafts(),
		create: (name, attributes) => onCreateWorker(name, attributes),
		refresh: () => recordActions.onRefresh(),
		rememberCreated: (worker) => record.rememberCreated(worker),
		openCreated: async (worker) => {
			await tick();
			person.workersSelectedId = worker.id;
			record.capture(null);
			panel.setSheet(mobileViewport.current);
		},
		reportAdded: (name, refreshed, edit) => {
			const added = refreshed ? m.workers_added({ name }) : m.workers_added_not_refreshed({ name });
			const undo =
				edit === null
					? undefined
					: singleEditUndo(edit, {
							workerName: name,
							refresh: () => recordActions.onRefresh(),
							fallback: m.workers_status_undo_failed()
						});
			editModel.report({ message: added, ...(undo ? { undo } : {}) });
		},
		reveal: () => scrollViewport?.scrollTo({ top: 0, behavior: reducedMotion ? 'auto' : 'smooth' }),
		focusTrigger: () =>
			void tick().then(() =>
				document.querySelector<HTMLElement>('[data-new-worker-trigger]')?.focus()
			)
	});
	const creatingProps = { onCreate: newWorker.create, onCancel: newWorker.cancel };
	/** Opening and closing the record: the sheet below `lg`, focus, and what is announced. */
	const panel = createPanelNavigation({
		person: () => person,
		isMobile: () => mobileViewport.current,
		checkedCount: () => selection.count,
		creating: () => newWorker.open,
		cancelCreating: () => newWorker.cancel(),
		openName: () => record.selectedWorker?.name ?? null,
		dropRecord: () => record.drop(),
		returnFocus: (closedId, originId) => gridFocus.afterClose(closedId, originId)
	});
	$effect(() => panel.forgetSheetWhenWide());
	$effect(() => panel.closeEmptySummary());

	function currentFiltersHash() {
		return filterParamsKey(new URLSearchParams(window.location.search));
	}

	/**
	 * The open record's cohort: which Worker is open, the rows it was opened from, where
	 * Previous and Next walk, and where closing returns focus.
	 */
	const record = createRecordCohort({
		person: () => person,
		rows: () => rows,
		data: () => data,
		flushDrafts: () => editModel.flushDrafts(),
		scrollToRow: (index) => virtualization.scrollToIndex(index),
		isMobile: () => mobileViewport.current,
		setSheet: (open) => panel.setSheet(open),
		focusHeading: () => panel.focusRecordHeading(),
		closeRecord: () => panel.closeRecordPanel(),
		filtersHash: currentFiltersHash
	});

	/** Follows the organizer's own filter or sort change: rebuilds the cohort and announces it. */
	const cohortRebuild = createCohortRebuild({
		person: () => person,
		rows: () => rows,
		intentKey: () =>
			JSON.stringify([
				filterColumnIds.map((columnId) => table.getColumn(columnId)?.getFilterValue() ?? null),
				table.getAllLeafColumns().map((column) => column.getIsSorted())
			]),
		filtersHash: currentFiltersHash,
		flushDrafts: () => editModel.flushDrafts(),
		setSheet: (open) => panel.setSheet(open),
		isMobile: () => mobileViewport.current
	});

	$effect(() => panel.announceRecord());
	$effect(() => panel.closeRecordOnCheck());
	const cardOpen = $derived(newWorker.open || !!record.selectedWorker || record.cohortEmpty);

	/** What the desktop card last showed; the outro keeps showing it once the selection is gone. */
	let heldCard = $state<{
		worker: (typeof rows)[number]['original'] | null;
		creating: boolean;
	}>({ worker: null, creating: false });
	$effect.pre(() => {
		if (cardOpen) {
			heldCard = {
				worker: newWorker.open ? null : (record.selectedWorker ?? null),
				creating: newWorker.open
			};
		}
	});

	/**
	 * A row click. Anything being typed in the panel is saved first; a draft the
	 * core refuses keeps the selection where it was and leaves the editor open.
	 */
	async function onSelectWorker(workerId: string): Promise<boolean> {
		panel.leaveSummary();
		if (workerId === person.workersSelectedId && !newWorker.open) {
			panel.setSheet(mobileViewport.current);
			return true;
		}
		if (!(await editModel.flushDrafts())) return false;
		person.workersSelectedId = workerId;
		panel.setSheet(mobileViewport.current);
		return true;
	}

	/** Selects the Worker on the Mapping (private memory, never the address) and opens it. */
	function onShowOnMapping(workerId: string) {
		person.mapSelectedId = workerId;
		void goto(resolve('/mapping'));
	}

	/** A row opened from the table: the record opens and the rows now showing become its cohort. */
	async function onOpenRow(workerId: string): Promise<boolean> {
		const rowElement =
			scrollViewport?.querySelector<HTMLElement>(`tr[data-worker-id="${CSS.escape(workerId)}"]`) ??
			null;
		const opened = await onSelectWorker(workerId);
		if (opened) {
			const columnId = effectiveActive?.columnId ?? 'name';
			recordOrigin.capture(workerId, columnId, rowElement);
			record.capture({ workerId, columnId });
		}
		return opened;
	}

	// The top bar's New Worker: answer each request made after this table mounted.
	let answeredNewWorkerRequests = untrack(() => editModel.newWorkerRequests);
	$effect(() => {
		const requests = editModel.newWorkerRequests;
		if (requests === answeredNewWorkerRequests) return;
		answeredNewWorkerRequests = requests;
		untrack(() => void newWorker.begin());
	});

	/** Focus entering the grid (Tab, or a click on the viewport) lands on the active cell. */
	function onViewportFocus(event: FocusEvent) {
		if (event.target !== event.currentTarget || mobileViewport.current || !effectiveActive) return;
		void keyboard.focusCell(effectiveActive.workerId, effectiveActive.columnId);
	}

	// The open record stays open through filters; it closes only when the Worker is gone.
	$effect(() => {
		record.forgetListed();
		if (person.workersSelectedId !== null && !record.selectedWorker)
			person.workersSelectedId = null;
	});

	const renderItems = $derived.by(() => {
		const items: DataTableRenderItem<TableRow>[] = [];
		for (const row of rows) items.push({ key: row.id, row });
		return items;
	});

	const virtualization = createDataTableVirtualizer(
		() => renderItems,
		() => scrollViewport,
		table.getRowModel().rows.length
	);
	const activeRowMounted = $derived(
		!!effectiveActive &&
			virtualization.virtualItems.some(
				(item) => renderItems[item.index]?.key === effectiveActive.workerId
			)
	);

	$effect(() =>
		editModel.setWorkersConfirmedHandler(
			createConfirmEdits({
				rowIds: () => rows.map((row) => row.original.id),
				viewport: () => scrollViewport,
				showRow: (index, workerId) => {
					virtualization.scrollToIndex(index);
					void keyboard.focusCell(workerId, effectiveActive?.columnId ?? 'name');
				}
			})
		)
	);

	/** The filterable columns, in the order the filter bar presents them. */
	const filterColumnIds = $derived([
		'name',
		'languages',
		'assessment',
		...attributes.map((a) => a.id),
		'agitations'
	]);

	/** The filters as the address encodes them, and what the table is filtered by in words. */
	const urlFilters = createWorkersUrlFilters({
		filterValue: (columnId) => table.getColumn(columnId)?.getFilterValue(),
		attributes: () => attributes,
		agitations: () => agitations
	});

	const nameSearchActive = $derived.by(() => {
		const search = table.getColumn('name')?.getFilterValue();
		return typeof search === 'string' && search.length > 0;
	});

	function clearSearch() {
		table.getColumn('name')?.setFilterValue(undefined);
	}

	function clearFilters() {
		for (const columnId of filterColumnIds) {
			table.getColumn(columnId)?.setFilterValue(undefined);
		}
	}
</script>

{#snippet workersEmptyState()}
	<EmptyState
		workerCount={data.length}
		activeFilterNames={urlFilters.activeFilterNames}
		{nameSearchActive}
		onAddFirst={() => editModel.requestNewWorker()}
		onClearSearch={clearSearch}
		onClearFilters={clearFilters}
	/>
{/snippet}

<!-- Padding leaves room for the panel's ring and shadow; nothing above this clips overflow.
     The record card extends 0.625rem above the table and shares its bottom edge.
     The bottom edge sits where the Mapping canvas's does: flush with the shell's gutter. -->
<div class="relative flex h-full min-h-0 min-w-0 flex-col px-1">
	<div
		class="relative flex min-h-0 min-w-0 flex-1 gap-4"
		style="--workers-card-width: 21rem"
		style:--workers-card-space={!mobileViewport.current && cardOpen
			? 'var(--workers-card-width)'
			: '0px'}
	>
		<div
			bind:clientWidth={frameWidth}
			class="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden {workspaceSurface}"
		>
			<p class="sr-only" aria-live="polite" aria-atomic="true" data-testid="workers-column-notice">
				{columnOrder.columnMoveNotice}
			</p>
			<p class="sr-only" aria-live="polite" aria-atomic="true" data-testid="workers-record-notice">
				{panel.recordNotice}
			</p>
			<p class="sr-only" aria-live="polite" aria-atomic="true" data-testid="workers-cohort-notice">
				{cohortRebuild.notice}
			</p>
			<DataTableFilterBar
				{table}
				{attributes}
				{agitations}
				{languages}
				{savedViews}
				{selection}
				onOpenSummary={panel.openSummary}
				workerCount={table.getFilteredRowModel().rows.length}
			>
				{#snippet bulkActions()}
					<DataTableBulkBar
						{selection}
						workers={data}
						{attributes}
						{languages}
						{reportEdit}
						onErrorChange={(message) => (bulkErrorMessage = message)}
						onBeforeDelete={gridFocus.noteRemoval}
						onAfterDelete={gridFocus.afterRemoval}
						onFocusReturn={gridFocus.afterRemoval}
					/>
				{/snippet}
			</DataTableFilterBar>
			<SavedViewReviewDialog views={savedViews} {attributes} />
			<!-- Keep each column in place when opening a Worker, but make the last
                 column reachable without closing the card. Only the scrollport narrows. -->
			<div class="grid-frame relative flex min-h-28 min-w-0 flex-1 flex-col">
				<!-- Span both sides of the scroll edge because the viewport and sticky
				     header can round independently. Keep the toolbar divider on top. -->
				<div
					aria-hidden="true"
					class="pointer-events-none absolute inset-x-0 -top-px z-30 h-[3px] border-t border-rule bg-toolbar"
				></div>
				<!-- svelte-ignore a11y_no_static_element_interactions -->
				<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
				<div
					bind:this={scrollViewport}
					data-testid="workers-scroll-viewport"
					data-scrollbar-stable
					data-overflow={columnFit.overflowing}
					data-keyboard-nav={keyboard.navigating}
					tabindex={!mobileViewport.current && effectiveActive && !activeRowMounted ? 0 : undefined}
					onpointermove={() => keyboard.setNavigating(false)}
					onpointerdown={() => {
						keyboard.setNavigating(false);
						keyboard.endRange();
					}}
					onkeydown={onViewportKeydown}
					onfocus={onViewportFocus}
					style="--workers-table-name-w: {nameRem}rem;"
					class={cn(
						'min-h-0 min-w-0 flex-1 overflow-x-auto overflow-y-auto overscroll-x-none **:data-table-viewport:overflow-visible! [&[data-overflow=true]_[data-pin=name]]:shadow-[inset_-1px_0_0_var(--rule)]',
						mobileViewport.current && rows.length === 0 && !newWorker.open && 'max-lg:flex-none'
					)}
				>
					<Table.Root
						role={mobileViewport.current ? undefined : 'grid'}
						aria-label={m.workers_table_label()}
						aria-rowcount={mobileViewport.current
							? undefined
							: rows.length + 1 + (newWorker.open ? 1 : 0)}
						aria-colcount={mobileViewport.current ? undefined : tableColspan}
						class="w-auto table-fixed p-0"
						style={resize.sizes
							? `${columnFit.style}width:${resize.sizes.total}px;`
							: columnFit.style}
						data-stack-headings={(!mobileViewport.current &&
							attributes.length < WIDE_ATTRIBUTES_MIN &&
							columnFit.shrinking) ||
							undefined}
					>
						<HeaderRow {table} {columnOrder} {resize} isMobile={mobileViewport.current} />
						<Table.Body>
							{#if newWorker.open}
								<NewWorkerRow
									columns={table.getVisibleLeafColumns()}
									grid={!mobileViewport.current}
								/>
							{/if}
							{#if rows.length === 0 && !newWorker.open && !mobileViewport.current}
								<Table.Row>
									<Table.Cell colspan={tableColspan} class="h-32">
										{@render workersEmptyState()}
									</Table.Cell>
								</Table.Row>
							{:else}
								{#if virtualization.paddingTop > 0}
									<DataTableVirtualSpacer
										height={virtualization.paddingTop}
										colspan={tableColspan}
									/>
								{/if}
								{#each virtualization.virtualItems as virtualItem (virtualItem.key)}
									{@const item = renderItems[virtualItem.index]}
									{#if item}
										<DataTableRow
											bind:rowRef={virtualization.rowElements[virtualItem.index]}
											row={item.row}
											virtualIndex={virtualItem.index}
											rowIndex={virtualItem.index + 2}
											onSelect={onOpenRow}
											onClose={panel.closeRecordPanel}
											onMove={keyboard.move}
											onToggle={onToggleRow}
											grid={!mobileViewport.current}
											activeColumnId={effectiveActive?.workerId === item.row.id
												? effectiveActive.columnId
												: null}
											onActivate={activateCell}
											checked={selection.isSelected(item.row.id)}
											lastOpened={!cardOpen &&
												selection.count === 0 &&
												heldCard.worker?.id === item.row.id}
											open={!newWorker.open && item.row.id === person.workersSelectedId}
										/>
									{/if}
								{/each}
								{#if virtualization.paddingBottom > 0}
									<DataTableVirtualSpacer
										height={virtualization.paddingBottom}
										colspan={tableColspan}
									/>
								{/if}
							{/if}
						</Table.Body>
					</Table.Root>
				</div>
				{#if rows.length === 0 && !newWorker.open && mobileViewport.current}
					<div
						class="grid min-h-0 flex-1 place-items-center overflow-hidden p-4"
						data-testid="workers-empty-state"
					>
						{@render workersEmptyState()}
					</div>
				{/if}
				{#if resize.guide !== null}
					<div
						aria-hidden="true"
						class="pointer-events-none absolute top-0 bottom-0 z-30 w-px bg-ink"
						style:left="{resize.guide}px"
					></div>
				{/if}
				{#if columnFit.overflowing && !columnFit.scrolledToEnd}
					<div
						data-testid="workers-scroll-fade"
						aria-hidden="true"
						class="pointer-events-none absolute inset-y-0 right-0 w-10 bg-linear-to-l from-panel to-transparent"
					></div>
				{/if}
			</div>
			<!-- Reserve the normal shortcut footer slot with the Escape summary while rows are selected. -->
			<div class="relative flex shrink-0 flex-col lg:min-h-12">
				<ShortcutHints hasSelection={selection.count > 0} />
				{#if bulkErrorMessage}
					<p class="border-t border-rule bg-inset px-3 py-1.5 text-xs lg:px-4" role="alert">
						<SaveStatus state="failed">{bulkErrorMessage}</SaveStatus>
					</p>
				{/if}
				<StatusLine />
			</div>
		</div>
		<RecordCard
			actions={recordActions}
			isMobile={mobileViewport.current}
			open={cardOpen}
			motion={cardMotion}
			railWorker={heldCard.worker}
			railCreating={heldCard.creating ? creatingProps : null}
			onCloseRail={panel.closeRecordPanel}
			sheetWorker={newWorker.open || !panel.sheetRequested || panel.summaryMode
				? null
				: (record.selectedWorker ?? null)}
			sheetCreating={newWorker.open ? creatingProps : null}
			sheetCheckedCount={panel.summaryMode ? selection.count : 0}
			summaryOpen={panel.summaryMode && panel.sheetRequested && !newWorker.open}
			onCloseSheet={panel.closeSheet}
			origin={recordOrigin.current}
			workers={data}
			{attributes}
			{agitations}
			{languages}
			cohort={record.cohort}
			{onShowOnMapping}
			{onSelectWorker}
			onEditSaved={reportEdit}
			onBeforeDelete={gridFocus.noteRemoval}
			onAfterDelete={gridFocus.afterRemoval}
		/>
	</div>
</div>

<style>
	/* An opaque heading and selection gutter stay legible over scrolled cells.
	   Paint rules inside the cells to keep pinned and resized columns aligned. */
	.grid-frame :global(thead th) {
		/* The pinned Name divider owns box-shadow when the table overflows. */
		background: linear-gradient(var(--ink), var(--ink)) bottom / 100% 1px no-repeat var(--toolbar);
	}
	.grid-frame :global(tbody tr) {
		border-color: var(--rule-soft);
	}
	.grid-frame :global(td[data-pin='select']) {
		background-color: var(--toolbar);
	}
	.grid-frame :global(tr[aria-current='true']:not([data-state='selected']) > td) {
		background-color: var(--inset);
	}
	.grid-frame :global(tr[aria-current='true'] > td) {
		background-image:
			linear-gradient(var(--rule-strong), var(--rule-strong)),
			linear-gradient(var(--rule-strong), var(--rule-strong));
		background-position: top, bottom;
		background-size: 100% 1px;
		background-repeat: no-repeat;
	}
	.grid-frame :global(tr[aria-current='true'] > td[data-pin='select']) {
		background-color: var(--action);
		--focus: var(--on-action);
	}
	.grid-frame :global(tr[aria-current='true'] > td[data-pin='select'] input:checked) {
		box-shadow: 0 0 0 1px var(--on-action);
	}
	.grid-frame :global(tr[aria-current='true'] > td[data-pin='select']:focus-visible) {
		outline-color: var(--on-action);
	}
	.grid-frame :global(td[data-pin='name'] [data-name-cell]) {
		transition: color var(--motion-fast) var(--ease-out);
	}
	.grid-frame :global(tr[data-state='selected'] > td:first-child) {
		box-shadow: inset 2px 0 var(--action);
	}
	.grid-frame :global(tr[aria-current='true'] [data-name-cell]) {
		font-weight: 650;
	}
	.grid-frame :global(tr[data-last-opened] > td[data-pin='name']) {
		background-color: var(--inset);
	}
	.grid-frame :global(tr[data-last-opened] [data-name-cell]) {
		font-weight: 650;
	}
	.grid-frame :global([data-cell-empty]) {
		color: var(--ink-3);
	}
	.grid-frame :global(th[data-drop-target='true']) {
		background: var(--inset);
		box-shadow: inset 3px 0 var(--action);
	}
	.grid-frame :global(td:has([aria-expanded='true'])) {
		outline: 1px solid var(--rule-strong);
		outline-offset: -2px;
	}

	.grid-frame {
		margin-inline-end: var(--workers-card-space);
	}

	.grid-frame :global([data-table-viewport]) {
		width: calc(100% + var(--workers-card-space));
	}

	/* Below lg every header carries two 44px controls, so the column keeps the width the
	   cell declared for its full label. The value rides each cell's custom property; the
	   table's fit logic and its desktop widths are untouched. */
	@media (width < 64rem) {
		:global([data-testid='workers-scroll-viewport'] th[data-workers-mobile-width]),
		:global([data-testid='workers-scroll-viewport'] td[data-workers-mobile-width]) {
			width: var(--workers-table-mobile-w) !important;
		}
	}
</style>
