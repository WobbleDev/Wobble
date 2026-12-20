<script lang="ts">
	/**
	 * The Workers table grid itself: the table, its filter bar, and the record panel (a rail on
	 * desktop, a sheet below it) opened from a row.
	 */
	import { tick, untrack } from 'svelte';
	import { fly } from 'svelte/transition';
	import { reducedMotion as motionIsReduced } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS, transitionParams } from '#lib/shell/motion-tokens.ts';
	import { type ColumnDef, createTable, FlexRender } from '@tanstack/svelte-table';
	import { IsMobile } from '#lib/hooks/is-mobile.svelte.ts';
	import { cn } from '#lib/utils.ts';
	import * as Table from '#lib/components/ui/table/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { columnStyle, pinClass, workersRowClass } from './columns/columns.ts';
	import { features, type DataTableEditReport, type DataTableFeatures } from './features.ts';
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import type { PersonPartition } from '#lib/shared/workers/person-state.svelte.ts';
	import { createRecordCohort } from './record/record-cohort.svelte.ts';
	import { filterParamsKey } from './filters/url-filters.svelte.ts';
	import DataTableRow from './rows/row.svelte';
	import { createNewWorker } from './rows/new-worker.svelte.ts';
	import RecordPanel from '../record-panel/record-panel.svelte';
	import DataTableFilterBar from './filters/filter-bar.svelte';
	import DataTableVirtualSpacer from './rows/virtual-spacer.svelte';
	import DataTableBulkBar from './bulk-actions/bulk-bar.svelte';
	import { createWorkersSelection } from './selection/selection.svelte.ts';
	import { createWorkersColumnOrder } from './columns/order-state.svelte.ts';
	import { createColumnResize, measureColumns } from './columns/column-resize.svelte.ts';
	import { createWorkersColumnFit } from './columns/column-fit.svelte.ts';
	import { createWorkersUrlFilters } from './filters/url-filters.svelte.ts';
	import { createWorkersKeyboard } from './keyboard/keyboard.svelte.ts';
	import { createCohortRebuild } from './record/cohort-rebuild.svelte.ts';
	import { createGridFocusReturn } from './keyboard/grid-focus-return.ts';
	import { selectShortcutHints } from './shortcut-hints.ts';
	import { confirmWorkerRows } from '#lib/shared/ui/confirm-change.ts';
	import { createRecordOrigin } from '../record-panel/record-origin.svelte.ts';
	import StatusLine from '#lib/features/workers/status-line.svelte';
	import { getEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import {
		createDataTableVirtualizer,
		type DataTableRenderItem
	} from './rows/virtualizer.svelte.ts';
	import { nameColumnRem, WIDE_ATTRIBUTES_MIN } from './columns/workers-table-width.ts';
	import { createView, deleteView, listViews, updateView } from '#lib/client/views-api.ts';
	import { createSavedViews } from '#lib/features/saved-views/saved-views.svelte.ts';
	import SavedViewReviewDialog from '#lib/features/saved-views/saved-view-review-dialog.svelte';
	import {
		applyTableView,
		captureTableView,
		type WorkersTableViewPort
	} from './views/table-view.ts';
	import type {
		Agitation,
		AssessmentOption,
		Language,
		WorkerAttributeValue,
		WorkerAttributeValues,
		Worker,
		WorkerNote,
		WorkerNoteEdit,
		WorkerNoteInput,
		WorkerTextField
	} from '#lib/domain-vocabulary.ts';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { formatList } from '#lib/i18n/format.ts';

	type DataTableProps = {
		columns: ColumnDef<DataTableFeatures, Worker>[];
		data: Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		agitations: readonly Agitation[];
		languages: readonly Language[];
		onUpdateAttribute: (
			workerId: string,
			attributeId: string,
			value: WorkerAttributeValue
		) => Promise<void>;
		onUpdateAssessment: (workerId: string, assessment: AssessmentOption) => Promise<void>;
		onDeleteWorker: (workerId: string) => Promise<void>;
		onUpdateLanguages: (workerId: string, languageIds: string[]) => Promise<void>;
		/** Writes one of the Worker's free-text fields from the record panel. */
		onUpdateField: (workerId: string, field: WorkerTextField, value: string) => Promise<void>;
		/** Adds a Note from the record panel, answering the stored record. */
		onAddNote: (workerId: string, note: WorkerNoteInput) => Promise<Worker>;
		/** Takes one Note off the Worker by id. */
		onDeleteNote: (workerId: string, noteId: string) => Promise<void>;
		onEditNote: (workerId: string, edit: WorkerNoteEdit) => Promise<void>;
		/** Puts a deleted Note back exactly as it was. */
		onRestoreNote: (workerId: string, note: WorkerNote) => Promise<void>;
		/** Adds one Relationship pair from the record panel. */
		onAddRelationship: (workerId: string, otherWorkerId: string) => Promise<void>;
		/** Removes one Relationship pair from the record panel. */
		onRemoveRelationship: (workerId: string, otherWorkerId: string) => Promise<void>;
		/** Links one Agitation to a Worker from the record panel. */
		onAssignAgitation: (workerId: string, agitationId: string) => Promise<void>;
		/** Unlinks one Agitation from a Worker from the record panel. */
		onUnassignAgitation: (workerId: string, agitationId: string) => Promise<void>;
		/** Creates a worksite Agitation or returns the existing text match. */
		onCreateAgitation: (text: string) => Promise<Agitation>;
		onRefresh: () => Promise<void>;
		/** Creates a Worker with the Attributes chosen in the New Worker panel. */
		onCreateWorker: (name: string, attributes: WorkerAttributeValues) => Promise<Worker>;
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
		onUpdateAttribute,
		onUpdateAssessment,
		onDeleteWorker,
		onUpdateLanguages,
		onUpdateField,
		onAddNote,
		onDeleteNote,
		onEditNote,
		onRestoreNote,
		onAddRelationship,
		onRemoveRelationship,
		onAssignAgitation,
		onUnassignAgitation,
		onCreateAgitation,
		onRefresh,
		onCreateWorker,
		initialFilters = [],
		person
	}: DataTableProps = $props();
	let scrollViewport = $state<HTMLElement | null>(null);
	/** The bulk bar's own element, measured so the fixed status line can sit above it. */
	let bulkBarElement = $state<HTMLDivElement | null>(null);
	/** The bulk bar's measured height in px; 0 while no rows are checked. */
	let bulkBarHeight = $state(0);
	/** The view's one status line; this table reports into it like every edit path. */
	const editModel = getEditModel();
	/** Captures the originating row center for the desktop record panel opening motion (5.01). */
	const recordOrigin = createRecordOrigin();

	function reportEdit(report: DataTableEditReport) {
		editModel.report(report);
	}

	// 4.20 / 11.13: confirm visible changed or restored rows once after a successful refresh.
	$effect(() => {
		return editModel.setWorkersConfirmedHandler((workerIds) => {
			const visibleIds = new Set(rows.map((row) => row.original.id));
			let outsideFiltersCount = 0;
			let firstOffscreenId: string | null = null;
			const toFlash: string[] = [];

			for (const id of workerIds) {
				if (!visibleIds.has(id)) {
					outsideFiltersCount += 1;
					continue;
				}
				const mounted = scrollViewport?.querySelector<HTMLElement>(
					`tr[data-worker-id="${CSS.escape(id)}"]`
				);
				if (mounted) {
					toFlash.push(id);
				} else if (firstOffscreenId === null) {
					firstOffscreenId = id;
				}
			}

			if (toFlash.length > 0) {
				void tick().then(() => confirmWorkerRows(scrollViewport, toFlash));
			}

			const targetId = firstOffscreenId;
			const showEditedWorker = targetId
				? () => {
						const index = rows.findIndex((row) => row.original.id === targetId);
						if (index < 0) return;
						virtualization.scrollToIndex(index);
						void keyboard.focusCell(targetId, effectiveActive?.columnId ?? 'name');
					}
				: null;

			return { outsideFiltersCount, showEditedWorker };
		});
	});

	// 4.10: track focus context for the footer shortcut hints without intercepting keys.
	let hintFocus = $state<{
		modalOrComposing: boolean;
		resizeHandleFocused: boolean;
		headerFocused: boolean;
		gridFocused: boolean;
	}>({
		modalOrComposing: false,
		resizeHandleFocused: false,
		headerFocused: false,
		gridFocused: false
	});

	const platformModifier =
		typeof navigator !== 'undefined' && /Mac|iPhone|iPad/i.test(navigator.userAgent) ? '⌘' : 'Ctrl';

	function updateHintFocus(target: EventTarget | null) {
		const el = target instanceof Element ? target : null;
		const composing = Boolean(
			el && el.closest('input, textarea, select, [contenteditable="true"], [role="combobox"]')
		);
		const modal = Boolean(el && el.closest('[role="dialog"], [role="alertdialog"]'));
		hintFocus = {
			modalOrComposing: modal || composing,
			resizeHandleFocused: Boolean(el?.closest('.resize-handle')),
			headerFocused: Boolean(el?.closest('thead th')),
			gridFocused: Boolean(el?.closest('tbody td[data-column-id]'))
		};
	}

	$effect(() => {
		const onFocusIn = (event: FocusEvent) => updateHintFocus(event.target);
		const onFocusOut = () => {
			void tick().then(() => updateHintFocus(document.activeElement));
		};
		document.addEventListener('focusin', onFocusIn);
		document.addEventListener('focusout', onFocusOut);
		return () => {
			document.removeEventListener('focusin', onFocusIn);
			document.removeEventListener('focusout', onFocusOut);
		};
	});

	// The header checkbox governs the rows the filters match, so the selection
	// follows the filtered row model — not the data prop, and not the mounted rows.
	const selection = createWorkersSelection(
		() => data,
		() => editModel.flushDrafts()
	);

	const activeShortcutHints = $derived(
		selectShortcutHints(
			{
				...hintFocus,
				hasSelection: selection.count > 0
			},
			{
				clearSelection: m.workers_clear_selection(),
				resize: m.workers_shortcut_resize(),
				resetWidth: m.workers_shortcut_reset_width(),
				moveColumn: m.workers_shortcut_move_column(),
				move: m.workers_shortcut_move(),
				select: m.workers_shortcut_select(),
				extend: m.workers_shortcut_extend(),
				find: m.workers_search_name(),
				newWorker: m.workers_new_worker()
			},
			platformModifier
		)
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
				updateAttribute: onUpdateAttribute,
				updateAssessment: onUpdateAssessment,
				updateLanguages: onUpdateLanguages,
				reportEdit,
				reportFailure: (message: string) => editModel.fail(message),
				refresh: onRefresh,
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

	// The status line is fixed to the viewport, so it reads the bulk bar's height from
	// here: measured rather than assumed, because a wrapped bar changes height.
	$effect(() => {
		const element = bulkBarElement;
		if (!element) {
			bulkBarHeight = 0;
			return;
		}
		const measure = () => (bulkBarHeight = element.offsetHeight);
		const observer = new ResizeObserver(measure);
		observer.observe(element);
		measure();
		return () => observer.disconnect();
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
	/** The table as a saved view reads and sets it: built per call, so it reads the state now. */
	function tableViewPort(): WorkersTableViewPort {
		const state = table.store.get();
		return {
			filterValue: (columnId) => table.getColumn(columnId)?.getFilterValue(),
			sorting: state.sorting ?? [],
			columnVisibility: state.columnVisibility ?? {},
			columnOrder: state.columnOrder ?? [],
			setColumnFilters: (filters) => table.setColumnFilters(filters),
			setSorting: (sorting) => table.setSorting(sorting),
			setColumnVisibility: (visibility) => table.setColumnVisibility(visibility),
			setColumnOrder: (order) => table.setColumnOrder(order)
		};
	}

	const savedViews = createSavedViews({
		kind: 'workers',
		api: {
			list: listViews,
			create: createView,
			update: updateView,
			remove: deleteView
		},
		vocabulary: () => ({ attributes, languages, agitations }),
		capture: () => captureTableView(tableViewPort(), { attributes, languages, agitations }),
		apply: (snapshot) =>
			applyTableView(tableViewPort(), snapshot, { attributes, languages, agitations })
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
		else if (person.workersSelectedId !== null) closeRecordPanel();
		else return;
		event.preventDefault();
	}

	/** Close the desktop card: drop the selection (or cancel creating) and return focus to the row. */
	function closeRecordPanel() {
		const id = person.workersSelectedId;
		const origin = person.workersReturn?.sourceFocus?.workerId ?? null;
		if (newWorker.open) newWorker.cancel();
		else record.drop();
		if (id !== null) void gridFocus.afterClose(id, origin);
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
	/** How far the record card slides in from the right, in px: the rail's width, 21rem. */
	const CARD_SLIDE_PX = 336;
	// opacity stays 1: fly's default fade-in leaves the translucent glass see-through, so the
	// Workers table shows through the card while it travels, and the backdrop blur pops at the end.
	const cardMotion = $derived({
		x: CARD_SLIDE_PX,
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
		refresh: () => onRefresh(),
		rememberCreated: (worker) => record.rememberCreated(worker),
		openCreated: async (worker) => {
			await tick();
			person.workersSelectedId = worker.id;
			record.capture(null);
			sheetRequested = mobileViewport.current;
		},
		reportAdded: (name, refreshed, created) => {
			// Undo is bound to this Worker by value (ticket 25).
			const added = refreshed ? m.workers_added({ name }) : m.workers_added_not_refreshed({ name });
			editModel.setStatus(added, async () => {
				await onDeleteWorker(created.id);
				await onRefresh();
			});
		},
		reveal: () => scrollViewport?.scrollTo({ top: 0, behavior: reducedMotion ? 'auto' : 'smooth' }),
		focusTrigger: () =>
			void tick().then(() =>
				document.querySelector<HTMLElement>('[data-new-worker-trigger]')?.focus()
			)
	});
	/**
	 * Below `lg` the record opens in a sheet, but only from an explicit row activation
	 * (click, tap, Enter): an open Worker carried over from a wider window, or one still
	 * open after a resize, never opens it. Cleared on close and when the window widens.
	 */
	let sheetRequested = $state(false);
	/**
	 * The sheet shows "N Selected" instead of a Worker: set by tapping the bulk bar's
	 * count (also an explicit activation), kept through the sheet's slide-out so it
	 * never flashes the empty hint, and dropped on the next row activation.
	 */
	let summaryMode = $state(false);
	$effect(() => {
		if (!mobileViewport.current) {
			sheetRequested = false;
			summaryMode = false;
		}
	});
	$effect(() => {
		if (selection.count === 0 && summaryMode) {
			summaryMode = false;
			sheetRequested = false;
		}
	});
	function openSummary() {
		summaryMode = mobileViewport.current;
		sheetRequested = mobileViewport.current;
	}
	/** Focus into the open record's heading, where a cohort step lands. */
	async function focusRecordHeading() {
		await tick();
		document
			.querySelector<HTMLElement>('[data-testid="record-panel"] [data-record-heading]')
			?.focus();
	}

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
		setSheet: (open) => (sheetRequested = open),
		focusHeading: focusRecordHeading,
		closeRecord: closeRecordPanel,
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
		setSheet: (open) => (sheetRequested = open),
		isMobile: () => mobileViewport.current
	});

	/**
	 * What a screen reader hears when the desktop record opens: the panel's own label.
	 * Cleared on close so reopening the same Worker announces again; the sheet below
	 * `lg` is a dialog and announces itself.
	 */
	let recordNotice = $state('');
	$effect(() => {
		if (mobileViewport.current || !record.selectedWorker) {
			recordNotice = '';
			return;
		}
		recordNotice = m.workers_panel_details_named({ name: record.selectedWorker.name });
	});

	/** Checking a row closes the desktop card for good: the open Worker is dropped, not parked. */
	$effect(() => {
		if (!mobileViewport.current && selection.count > 0 && !newWorker.open)
			person.workersSelectedId = null;
	});
	const cardOpen = $derived(newWorker.open || !!record.selectedWorker || record.cohortEmpty);

	/** What the desktop card last showed; the outro keeps showing it once the selection is gone. */
	let heldCard = $state<{
		worker: (typeof rows)[number]['original'] | null;
		creating: boolean;
		checkedCount: number;
	}>({ worker: null, creating: false, checkedCount: 0 });
	$effect.pre(() => {
		if (cardOpen) {
			heldCard = {
				worker: newWorker.open ? null : (record.selectedWorker ?? null),
				creating: newWorker.open,
				checkedCount: 0
			};
		}
	});

	/**
	 * A row click. Anything being typed in the panel is saved first; a draft the
	 * core refuses keeps the selection where it was and leaves the editor open.
	 */
	async function onSelectWorker(workerId: string): Promise<boolean> {
		summaryMode = false;
		if (workerId === person.workersSelectedId && !newWorker.open) {
			sheetRequested = mobileViewport.current;
			return true;
		}
		if (!(await editModel.flushDrafts())) return false;
		person.workersSelectedId = workerId;
		sheetRequested = mobileViewport.current;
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
	<div class="mx-auto flex max-w-prose flex-col items-center gap-1 text-center">
		{#if data.length === 0}
			<p class="text-sm font-medium">{m.workers_empty_title()}</p>
			<p class="text-sm text-muted-foreground">{m.workers_empty_body()}</p>
			<Button
				class="mt-2 min-h-tap lg:min-h-8"
				data-add-first-worker
				onclick={() => editModel.requestNewWorker()}
			>
				{m.workers_add_first_worker()}
			</Button>
		{:else}
			<p class="text-sm font-medium">
				{m.workers_no_match({
					filters: formatList(urlFilters.activeFilterNames)
				})}
			</p>
			<p class="text-sm text-muted-foreground">
				{m.workers_clear_filters_hint({ count: data.length })}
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
{/snippet}

<!-- Padding leaves room for the panel's ring and shadow; nothing above this clips overflow.
     The record card overhangs the table card by the same 0.625rem at its top and its bottom.
     The bottom edge sits where the Mapping canvas's does: flush with the shell's gutter.
     Below lg there is no panel, so the card runs down over the shell's bottom gutter
     (1rem) and the bulk bar, last in the card, ends at the bottom of the viewport. -->
<div
	class="relative flex h-full min-h-0 min-w-0 flex-col px-1 pt-1 pb-0 max-lg:h-[calc(100%+1rem)] max-lg:shrink-0"
>
	<div
		class="relative flex min-h-0 min-w-0 flex-1 gap-4"
		style="--workers-card-width: 21rem"
		style:--workers-card-space={!mobileViewport.current && cardOpen
			? 'var(--workers-card-width)'
			: '0px'}
	>
		<div
			bind:clientWidth={frameWidth}
			class="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden rounded-surface bg-panel shadow-surface"
		>
			<p class="sr-only" aria-live="polite" aria-atomic="true" data-testid="workers-column-notice">
				{columnOrder.columnMoveNotice}
			</p>
			<p class="sr-only" aria-live="polite" aria-atomic="true" data-testid="workers-record-notice">
				{recordNotice}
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
				workerCount={table.getFilteredRowModel().rows.length}
			/>
			<SavedViewReviewDialog views={savedViews} {attributes} />
			<!-- Keep each column in place when opening a Worker, but make the last
                 column reachable without closing the card. Only the scrollport narrows. -->
			<div class="grid-frame relative flex min-h-0 min-w-0 flex-1 flex-col">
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
						'min-h-0 min-w-0 flex-1 overflow-x-auto overflow-y-auto overscroll-x-none **:data-[slot=table-container]:overflow-visible! [&[data-overflow=true]_[data-pin=name]]:shadow-[inset_-1px_0_0_var(--rule)]',
						mobileViewport.current && rows.length === 0 && !newWorker.open && 'max-lg:flex-none'
					)}
				>
					<Table.Root
						role={mobileViewport.current ? undefined : 'grid'}
						aria-label={m.workers_table_label()}
						aria-rowcount={mobileViewport.current ? undefined : rows.length + 1}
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
						<Table.Header class="sticky top-0 z-20 bg-panel">
							{#each table.getHeaderGroups() as headerGroup (headerGroup.id)}
								<Table.Row aria-rowindex={mobileViewport.current ? undefined : 1}>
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
											data-drop-target={columnOrder.dropTargetColumnId === header.column.id ||
												undefined}
											ondragstart={(event: DragEvent) =>
												columnOrder.onHeaderDragStart(event, header.column.id)}
											ondragover={(event: DragEvent) =>
												columnOrder.onHeaderDragOver(event, header.column.id)}
											ondragleave={() => columnOrder.onHeaderDragLeave(header.column.id)}
											ondrop={(event: DragEvent) =>
												columnOrder.onHeaderDrop(event, header.column.id)}
											ondragend={columnOrder.clearColumnDrag}
											onkeydown={(event: KeyboardEvent) =>
												columnOrder.onHeaderKeydown(event, header.column.id)}
											data-pin={meta?.pin}
											style={width
												? `${columnStyle(meta) ?? ''}width:${width}px;`
												: columnStyle(meta)}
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
											{#if !mobileViewport.current && id !== 'selection'}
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
						<Table.Body>
							{#if newWorker.open}
								<Table.Row data-testid="new-worker-row" aria-current="true" class={workersRowClass}>
									{#each table.getVisibleLeafColumns() as column (column.id)}
										{@const meta = column.columnDef.meta}
										<Table.Cell
											data-column-id={column.id}
											data-workers-mobile-width={meta?.mobileWidth ? '' : undefined}
											data-pin={meta?.pin}
											style={columnStyle(meta)}
											class={cn(meta?.widthClass, pinClass(meta))}
										>
											{#if column.id === 'name'}
												<span class="block leading-tight wrap-anywhere whitespace-normal text-ink-3"
													>{m.workers_unnamed_worker()}</span
												>
											{/if}
										</Table.Cell>
									{/each}
								</Table.Row>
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
											rowIndex={rows.indexOf(item.row) + 2}
											onSelect={onOpenRow}
											onClose={closeRecordPanel}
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
			<!-- Reserve the normal hint slot, then let a wrapped bulk bar grow above
                 that floor. No row or scrollbar should end up behind its actions. -->
			<div
				class="relative flex shrink-0 flex-col max-lg:flex-col-reverse lg:min-h-12"
				style="--bulk-bar-height: {bulkBarHeight}px"
			>
				{#if activeShortcutHints.length > 0}
					<p
						data-testid="shortcut-hint"
						class="hidden h-12 max-h-12 flex-1 items-center gap-x-4 overflow-hidden border-t border-rule px-4 py-1 text-xs whitespace-nowrap text-ink-3 lg:flex lg:pe-[calc(1rem+var(--workers-card-space))]"
					>
						{#each activeShortcutHints as hint (hint.id)}
							<span class="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap"
								><kbd
									class="inline-flex h-5 items-center rounded-sm border border-rule bg-inset px-1 font-mono text-[0.6875rem] leading-none text-ink"
									>{hint.keys}</kbd
								><span>{hint.label}</span></span
							>
						{/each}
					</p>
				{/if}
				<DataTableBulkBar
					{selection}
					workers={data}
					{attributes}
					{languages}
					{reportEdit}
					onOpenSummary={openSummary}
					bind:barRef={bulkBarElement}
					onBeforeDelete={gridFocus.noteRemoval}
					onAfterDelete={gridFocus.afterRemoval}
					onFocusReturn={gridFocus.afterRemoval}
				/>
				<StatusLine />
			</div>
		</div>
		{#if !mobileViewport.current && cardOpen}
			<div
				class="absolute -top-2.5 right-0 -bottom-2.5 z-30 flex min-h-0"
				data-testid="record-card"
				transition:fly={cardMotion}
			>
				<RecordPanel
					onClose={closeRecordPanel}
					worker={heldCard.worker}
					origin={recordOrigin.current}
					creating={heldCard.creating
						? { onCreate: newWorker.create, onCancel: newWorker.cancel }
						: null}
					checkedCount={heldCard.checkedCount}
					workers={data}
					{attributes}
					{agitations}
					{languages}
					{onUpdateLanguages}
					{onShowOnMapping}
					{onSelectWorker}
					cohort={record.cohort}
					{onUpdateField}
					{onUpdateAssessment}
					{onUpdateAttribute}
					{onAddNote}
					{onDeleteNote}
					{onDeleteWorker}
					{onEditNote}
					{onRestoreNote}
					{onAddRelationship}
					{onRemoveRelationship}
					{onAssignAgitation}
					{onUnassignAgitation}
					{onCreateAgitation}
					{onRefresh}
					onEditSaved={reportEdit}
					onBeforeDelete={gridFocus.noteRemoval}
					onAfterDelete={gridFocus.afterRemoval}
				/>
			</div>
		{/if}
	</div>
</div>
{#if mobileViewport.current}
	<RecordPanel
		presentation="sheet"
		worker={newWorker.open || !sheetRequested || summaryMode
			? null
			: (record.selectedWorker ?? null)}
		checkedCount={summaryMode ? selection.count : 0}
		summaryOpen={summaryMode && sheetRequested && !newWorker.open}
		creating={newWorker.open ? { onCreate: newWorker.create, onCancel: newWorker.cancel } : null}
		workers={data}
		{attributes}
		{agitations}
		{languages}
		{onUpdateLanguages}
		{onShowOnMapping}
		{onSelectWorker}
		cohort={record.cohort}
		{onUpdateField}
		{onUpdateAssessment}
		{onUpdateAttribute}
		{onAddNote}
		{onDeleteNote}
		{onDeleteWorker}
		{onEditNote}
		{onRestoreNote}
		{onAddRelationship}
		{onRemoveRelationship}
		{onAssignAgitation}
		{onUnassignAgitation}
		{onCreateAgitation}
		{onRefresh}
		onEditSaved={reportEdit}
		onBeforeDelete={gridFocus.noteRemoval}
		onAfterDelete={gridFocus.afterRemoval}
		onClose={() => {
			sheetRequested = false;
			if (newWorker.open) newWorker.cancel();
			else if (!summaryMode) record.drop();
		}}
	/>
{/if}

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
		outline: 2px solid var(--ring);
		outline-offset: -2px;
	}

	.grid-frame :global(tr[aria-current='true']:not([aria-selected='true']) > td) {
		background-color: color-mix(in oklab, var(--action) 7%, var(--panel));
	}
	.grid-frame :global(td[data-pin='name'] [data-name-cell]) {
		transition: color var(--motion-fast) var(--ease-out);
	}
	.grid-frame :global(tr[aria-selected='true'] > td:first-child) {
		box-shadow: inset 2px 0 var(--action);
	}
	.grid-frame :global(tr[aria-current='true'] [data-name-cell]) {
		font-weight: 600;
	}
	.grid-frame :global(tr[data-last-opened] > td[data-pin='name']) {
		background-color: var(--inset);
	}
	.grid-frame :global(tr[data-last-opened] [data-name-cell]) {
		font-weight: 600;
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
	[data-testid='shortcut-hint'] {
		animation: actions-in var(--motion-base) var(--ease-out);
	}
	@keyframes actions-in {
		from {
			translate: 0 -3px;
			opacity: 0.45;
		}
	}

	.grid-frame {
		margin-inline-end: var(--workers-card-space);
	}

	.grid-frame :global([data-slot='table-container']) {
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
