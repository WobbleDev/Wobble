/**
 * Opening and closing the record panel: the narrow-screen sheet, where focus goes, what a screen
 * reader hears, and the rule that checking a row closes the record. The grid owns the table, the
 * panel and the effects; this holds their bodies and the state they keep.
 */
import { tick } from 'svelte';
import { m } from '#lib/paraglide/messages.js';
import type { PersonPartition } from '#lib/shared/workers/person-state.svelte.ts';

/** What the panel reads from the grid and asks it to do. */
export type PanelNavigationHost = {
	/** The open record and its return context. */
	person: () => PersonPartition;
	/** Whether the record rides in the narrow-screen sheet. */
	isMobile: () => boolean;
	/** How many rows are checked. */
	checkedCount: () => number;
	/** Whether a New Worker is being entered. */
	creating: () => boolean;
	cancelCreating: () => void;
	/** The name on the open record, or null with none open. */
	openName: () => string | null;
	/** Drops the open record and its cohort. */
	dropRecord: () => void;
	/** Puts focus back in the table once the record has closed. */
	returnFocus: (closedId: string, originId: string | null) => Promise<void>;
};

export function createPanelNavigation(host: PanelNavigationHost) {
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
	/**
	 * What a screen reader hears when the desktop record opens: the panel's own label.
	 * Cleared on close so reopening the same Worker announces again; the sheet below
	 * `lg` is a dialog and announces itself.
	 */
	let recordNotice = $state('');

	function setSheet(open: boolean) {
		sheetRequested = open;
	}

	function leaveSummary() {
		summaryMode = false;
	}

	function openSummary() {
		summaryMode = host.isMobile();
		sheetRequested = host.isMobile();
	}

	/** Close the desktop card: drop the selection (or cancel creating) and return focus to the row. */
	function closeRecordPanel() {
		const id = host.person().workersSelectedId;
		const origin = host.person().workersReturn?.sourceFocus?.workerId ?? null;
		if (host.creating()) host.cancelCreating();
		else host.dropRecord();
		if (id !== null) void host.returnFocus(id, origin);
	}

	/** Close the sheet: it places focus itself, and closing the summary keeps the open Worker. */
	function closeSheet() {
		sheetRequested = false;
		if (host.creating()) host.cancelCreating();
		else if (!summaryMode) host.dropRecord();
	}

	/** Focus into the open record's heading, where a cohort step lands. */
	async function focusRecordHeading() {
		await tick();
		document
			.querySelector<HTMLElement>('[data-testid="record-panel"] [data-record-heading]')
			?.focus();
	}

	/* The bodies of the grid's effects. */

	function forgetSheetWhenWide() {
		if (!host.isMobile()) {
			sheetRequested = false;
			summaryMode = false;
		}
	}

	function closeEmptySummary() {
		if (host.checkedCount() === 0 && summaryMode) {
			summaryMode = false;
			sheetRequested = false;
		}
	}

	function announceRecord() {
		const name = host.isMobile() ? null : host.openName();
		recordNotice = name === null ? '' : m.workers_panel_details_named({ name });
	}

	/** Checking a row closes the desktop card for good: the open Worker is dropped, not parked. */
	function closeRecordOnCheck() {
		if (!host.isMobile() && host.checkedCount() > 0 && !host.creating())
			host.person().workersSelectedId = null;
	}

	return {
		get sheetRequested() {
			return sheetRequested;
		},
		get summaryMode() {
			return summaryMode;
		},
		get recordNotice() {
			return recordNotice;
		},
		setSheet,
		leaveSummary,
		openSummary,
		closeRecordPanel,
		closeSheet,
		focusRecordHeading,
		forgetSheetWhenWide,
		closeEmptySummary,
		announceRecord,
		closeRecordOnCheck
	};
}
