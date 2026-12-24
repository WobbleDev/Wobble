/**
 * The TanStack Table features this grid registers. Add a feature here rather than
 * importing it wherever it is used.
 */
import {
	columnFilteringFeature,
	columnOrderingFeature,
	columnVisibilityFeature,
	createFilteredRowModel,
	createSortedRowModel,
	filterFn_includesString,
	rowSortingFeature,
	tableFeatures
} from '@tanstack/svelte-table';
import type { WorkerEdits } from '../worker-edits.ts';
import type { EditNumber } from '#lib/client/request-json.ts';
import type { WorkerAttributeValue } from '#lib/domain-vocabulary.ts';
import type { WorkersSelection } from './selection/selection.svelte.ts';

/**
 * What an Undo managed to put back. One that failed leaves its work outstanding for another
 * attempt.
 */
export type DataTableUndoResult = {
	/** Workers this call put back. */
	restored: number;
	/** Workers the Undo covered, once the core has answered. */
	total: number;
	/** Restorations still outstanding; calling the same Undo again retries them. */
	remaining: number;
	/** Why the Undo failed, if it did. */
	error: string | null;
	/** What to show instead of "Undone" when later edits were found and left in place. */
	keptMessage?: string;
	/** The reload after the Undo failed, if it did. */
	refreshError: string | null;
	/** The Workers put back by this attempt; absent when the core left any of them alone. */
	restoredWorkerIds?: readonly string[];
	/** Retries just that reload; present only for a single edit whose reload failed. */
	retryRefresh?: () => Promise<void>;
};

/**
 * A record edit, reported so the table can confirm it and offer Undo. `undo` is absent when
 * nothing was saved or changed, and for a deletion.
 */
export type DataTableEditReport = {
	message: string;
	/** Why the edit was refused. Nothing was saved. */
	error?: string;
	/** The core's stable code for that failure (ADR-0024), when the reply carried one.
	 *  The UI words the failure from it rather than showing the core's diagnostic. */
	errorCode?: string;
	/** The reload's own failure, when the Workers table could not be refreshed. */
	refreshError?: string;
	/** The Workers this edit changed. */
	changedWorkerIds?: readonly string[];
	/** Puts the change back. Calling it again retries only what is left. */
	undo?: () => Promise<DataTableUndoResult>;
	/** Retries just the reload; present only when that reload failed. */
	retryRefresh?: () => Promise<void>;
};

/** A column's declared width and horizontal padding, read by the header row and
 *  the body rows from one place so the two cannot drift apart. */
export type DataTableColumnMeta = {
	label?: string;
	widthClass?: string;
	/** Shares in the table's spare width when the columns fit the frame. */
	grow?: boolean;
	/** The column's width as a CSS length (rem, or the Name variable). */
	width?: string;
	/** The narrowest a shrinkable column gets before the table scrolls. */
	minWidth?: string;
	/** Below `lg`, the width that keeps the full header and its 44px controls. */
	mobileWidth?: string;
	/** Pinned columns stay in view while the table scrolls sideways. */
	pin?: 'select' | 'name';
	/** How a cell's value reads to assistive technology, in configured names. */
	describeValue?: (value: unknown) => string;
};

export type DataTableMeta = {
	updateAttribute: (
		workerId: string,
		attributeId: string,
		value: WorkerAttributeValue
	) => Promise<EditNumber>;
	setAssessment: WorkerEdits['setAssessment'];
	updateLanguages: (workerId: string, languageIds: string[]) => Promise<EditNumber>;
	reportEdit: (report: DataTableEditReport) => void;
	/** Shows a write that did not save, in plain words. */
	reportFailure: (message: string) => void;
	/** Reloads the Workers table; the writes above do not reload it themselves. */
	refresh: () => Promise<void>;
	selection?: WorkersSelection;
};

// New in v9: declare the features this table uses — anything you don't
// register is tree-shaken out of the bundle.
export const features = tableFeatures({
	columnFilteringFeature,
	columnOrderingFeature,
	columnVisibilityFeature,
	rowSortingFeature,
	filteredRowModel: createFilteredRowModel(),
	sortedRowModel: createSortedRowModel(),
	filterFns: { includesString: filterFn_includesString },
	tableMeta: {} as DataTableMeta,
	columnMeta: {} as DataTableColumnMeta
});

// Pass this as the first generic argument to `ColumnDef`, `Column`, `Table`,
// and `Row` so each type knows which feature APIs are available.
export type DataTableFeatures = typeof features;
