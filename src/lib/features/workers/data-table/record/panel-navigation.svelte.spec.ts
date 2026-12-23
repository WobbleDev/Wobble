import { afterEach, describe, expect, it, vi } from 'vitest';
import { m } from '#lib/paraglide/messages.js';
import { PersonPartition } from '#lib/shared/workers/person-state.svelte.ts';
import { createPanelNavigation } from './panel-navigation.svelte.ts';

/** A plain host: the grid's answers are fields a test sets, and what it is asked is recorded. */
function setup({ mobile = false } = {}) {
	const person = new PersonPartition();
	const grid = {
		mobile,
		checked: 0,
		creating: false,
		openName: null as string | null
	};
	const cancelCreating = vi.fn();
	const dropRecord = vi.fn(() => {
		person.workersSelectedId = null;
		person.workersReturn = null;
	});
	const returnFocus = vi.fn(async () => {});
	const panel = createPanelNavigation({
		person: () => person,
		isMobile: () => grid.mobile,
		checkedCount: () => grid.checked,
		creating: () => grid.creating,
		cancelCreating,
		openName: () => grid.openName,
		dropRecord,
		returnFocus
	});
	/** The record as a row click leaves it: open, with the cell it was opened from. */
	function open(workerId: string, originId = workerId) {
		person.workersSelectedId = workerId;
		person.workersReturn = {
			sourceRoute: 'workers',
			sourceFocus: { workerId: originId, columnId: 'name' },
			returnFiltersHash: ''
		};
	}
	return { panel, person, grid, open, cancelCreating, dropRecord, returnFocus };
}

afterEach(() => vi.unstubAllGlobals());

describe('opening the record', () => {
	it('opens the sheet only where there is one', () => {
		const wide = setup();
		wide.panel.openSummary();
		expect(wide.panel.sheetRequested).toBe(false);
		expect(wide.panel.summaryMode).toBe(false);

		const narrow = setup({ mobile: true });
		narrow.panel.openSummary();
		expect(narrow.panel.sheetRequested).toBe(true);
		expect(narrow.panel.summaryMode).toBe(true);
		narrow.panel.leaveSummary();
		expect(narrow.panel.summaryMode).toBe(false);
		expect(narrow.panel.sheetRequested).toBe(true);
	});

	it('announces the open record on a wide window and clears on close', () => {
		const { panel, grid } = setup();
		grid.openName = 'Ada Lovelace';
		panel.announceRecord();
		expect(panel.recordNotice).toBe(m.workers_panel_details_named({ name: 'Ada Lovelace' }));

		grid.openName = null;
		panel.announceRecord();
		expect(panel.recordNotice).toBe('');

		grid.openName = 'Ada Lovelace';
		grid.mobile = true;
		panel.announceRecord();
		expect(panel.recordNotice).toBe('');
	});

	it('forgets the sheet when the window widens', () => {
		const { panel, grid } = setup({ mobile: true });
		panel.openSummary();
		panel.forgetSheetWhenWide();
		expect(panel.sheetRequested).toBe(true);

		grid.mobile = false;
		panel.forgetSheetWhenWide();
		expect(panel.sheetRequested).toBe(false);
		expect(panel.summaryMode).toBe(false);
	});

	it('focuses the open record’s heading', async () => {
		const focus = vi.fn();
		const querySelector = vi.fn(() => ({ focus }));
		vi.stubGlobal('document', { querySelector });
		await setup().panel.focusRecordHeading();
		expect(querySelector).toHaveBeenCalledWith(
			'[data-testid="record-panel"] [data-record-heading]'
		);
		expect(focus).toHaveBeenCalled();
	});
});

describe('closing the record', () => {
	it('drops the record and returns focus to the row it was opened from', () => {
		const { panel, open, dropRecord, cancelCreating, returnFocus } = setup();
		open('b', 'a');
		panel.closeRecordPanel();
		expect(dropRecord).toHaveBeenCalled();
		expect(cancelCreating).not.toHaveBeenCalled();
		// Read before the drop, which forgets both.
		expect(returnFocus).toHaveBeenCalledWith('b', 'a');
	});

	it('moves no focus when nothing was open', () => {
		const { panel, returnFocus } = setup();
		panel.closeRecordPanel();
		expect(returnFocus).not.toHaveBeenCalled();
	});

	it('cancels a new Worker and keeps the record that was open before it', () => {
		const { panel, person, grid, open, dropRecord, cancelCreating, returnFocus } = setup();
		open('a');
		grid.creating = true;
		panel.closeRecordPanel();
		expect(cancelCreating).toHaveBeenCalled();
		expect(dropRecord).not.toHaveBeenCalled();
		expect(person.workersSelectedId).toBe('a');
		expect(returnFocus).toHaveBeenCalledWith('a', 'a');
	});

	it('closes the sheet, dropping the record or cancelling a new Worker', () => {
		const { panel, grid, open, dropRecord, cancelCreating, returnFocus } = setup({ mobile: true });
		open('a');
		panel.setSheet(true);
		panel.closeSheet();
		expect(panel.sheetRequested).toBe(false);
		expect(dropRecord).toHaveBeenCalledTimes(1);

		grid.creating = true;
		panel.closeSheet();
		expect(cancelCreating).toHaveBeenCalledTimes(1);
		expect(dropRecord).toHaveBeenCalledTimes(1);
		// The sheet places focus itself.
		expect(returnFocus).not.toHaveBeenCalled();
	});

	it('keeps the open record when the sheet showing the selection closes', () => {
		const { panel, open, dropRecord } = setup({ mobile: true });
		open('a');
		panel.openSummary();
		panel.closeSheet();
		expect(dropRecord).not.toHaveBeenCalled();
		expect(panel.summaryMode).toBe(true);
	});
});

describe('checking rows', () => {
	it('drops the open record on a wide window', () => {
		const { panel, person, grid, open } = setup();
		open('a');
		panel.closeRecordOnCheck();
		expect(person.workersSelectedId).toBe('a');

		grid.checked = 1;
		panel.closeRecordOnCheck();
		expect(person.workersSelectedId).toBeNull();
	});

	it('keeps it in the sheet and while a new Worker is entered', () => {
		const { panel, person, grid, open } = setup({ mobile: true });
		open('a');
		grid.checked = 1;
		panel.closeRecordOnCheck();
		expect(person.workersSelectedId).toBe('a');

		grid.mobile = false;
		grid.creating = true;
		panel.closeRecordOnCheck();
		expect(person.workersSelectedId).toBe('a');
	});

	it('closes the selection summary once nothing is checked', () => {
		const { panel, grid } = setup({ mobile: true });
		grid.checked = 2;
		panel.openSummary();
		panel.closeEmptySummary();
		expect(panel.summaryMode).toBe(true);

		grid.checked = 0;
		panel.closeEmptySummary();
		expect(panel.summaryMode).toBe(false);
		expect(panel.sheetRequested).toBe(false);
	});
});
