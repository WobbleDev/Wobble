import { describe, expect, it } from 'vitest';
import { selectShortcutHints } from './shortcut-hints.ts';

const copy = {
	clearSelection: 'Clear selection',
	resize: 'Resize',
	resetWidth: 'Reset width',
	moveColumn: 'Move column',
	move: 'Move',
	select: 'Select',
	extend: 'Extend',
	find: 'Search Name',
	newWorker: 'New Worker'
};

describe('selectShortcutHints', () => {
	it('hides hints when modal or composing', () => {
		expect(
			selectShortcutHints(
				{
					modalOrComposing: true,
					hasSelection: true,
					resizeHandleFocused: true,
					headerFocused: true,
					gridFocused: true
				},
				copy,
				'⌘'
			)
		).toEqual([]);
	});

	it('prioritizes selection over resize, header, grid, and default', () => {
		expect(
			selectShortcutHints(
				{
					modalOrComposing: false,
					hasSelection: true,
					resizeHandleFocused: true,
					headerFocused: true,
					gridFocused: true
				},
				copy,
				'⌘'
			)
		).toEqual([{ id: 'clear-selection', keys: 'Esc', label: 'Clear selection' }]);
	});

	it('returns resize, header, grid, and default hints in order', () => {
		expect(
			selectShortcutHints(
				{
					modalOrComposing: false,
					hasSelection: false,
					resizeHandleFocused: true,
					headerFocused: true,
					gridFocused: true
				},
				copy,
				'⌘'
			).map((hint) => hint.id)
		).toEqual(['resize', 'reset-width']);

		expect(
			selectShortcutHints(
				{
					modalOrComposing: false,
					hasSelection: false,
					resizeHandleFocused: false,
					headerFocused: true,
					gridFocused: true
				},
				copy,
				'⌘'
			).map((hint) => hint.id)
		).toEqual(['move-column']);

		expect(
			selectShortcutHints(
				{
					modalOrComposing: false,
					hasSelection: false,
					resizeHandleFocused: false,
					headerFocused: false,
					gridFocused: true
				},
				copy,
				'⌘'
			).map((hint) => hint.id)
		).toEqual(['move', 'select', 'extend']);

		expect(
			selectShortcutHints(
				{
					modalOrComposing: false,
					hasSelection: false,
					resizeHandleFocused: false,
					headerFocused: false,
					gridFocused: false
				},
				copy,
				'Ctrl'
			)
		).toEqual([
			{ id: 'find', keys: 'Ctrl + F', label: 'Search Name' },
			{ id: 'new-worker', keys: 'Ctrl + N', label: 'New Worker' }
		]);
	});
});
