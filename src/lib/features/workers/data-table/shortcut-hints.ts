/**
 * Pure context selector for the Workers table footer shortcut hints (4.10).
 * Never adds or intercepts keyboard handlers; only derives ordered display pairs.
 */

export type ShortcutHintContext = {
	/** True when a modal dialog/sheet or composing input owns keyboard input. */
	modalOrComposing: boolean;
	/** True when one or more rows are checked for bulk action. */
	hasSelection: boolean;
	/** True when focus is on a column resize handle. */
	resizeHandleFocused: boolean;
	/** True when focus is on a movable column header cell or sort button. */
	headerFocused: boolean;
	/** True when focus is inside the desktop grid. */
	gridFocused: boolean;
};

export type ShortcutHintPair = {
	id: string;
	keys: string;
	label: string;
};

export type ShortcutHintCopy = {
	clearSelection: string;
	resize: string;
	resetWidth: string;
	moveColumn: string;
	move: string;
	select: string;
	extend: string;
	find: string;
	newWorker: string;
};

/**
 * Returns the ordered shortcut pairs for the current focus/selection context.
 * Priority order:
 * 1. Modal or composing input -> hidden (empty list)
 * 2. Selection -> Esc Clear selection
 * 3. Resize handle -> ← → Resize, Home Reset width
 * 4. Focused header -> Alt + ← → Move column
 * 5. Grid -> ↑ ↓ Move, Space Select, Shift + ↑ ↓ Extend
 * 6. Default -> Find and New worker shortcuts
 */
export function selectShortcutHints(
	context: ShortcutHintContext,
	copy: ShortcutHintCopy,
	platformModifier: string
): ShortcutHintPair[] {
	if (context.modalOrComposing) return [];
	if (context.hasSelection) {
		return [{ id: 'clear-selection', keys: 'Esc', label: copy.clearSelection }];
	}
	if (context.resizeHandleFocused) {
		return [
			{ id: 'resize', keys: '← →', label: copy.resize },
			{ id: 'reset-width', keys: 'Home', label: copy.resetWidth }
		];
	}
	if (context.headerFocused) {
		return [{ id: 'move-column', keys: 'Alt + ← →', label: copy.moveColumn }];
	}
	if (context.gridFocused) {
		return [
			{ id: 'move', keys: '↑ ↓', label: copy.move },
			{ id: 'select', keys: 'Space', label: copy.select },
			{ id: 'extend', keys: 'Shift + ↑ ↓', label: copy.extend }
		];
	}
	return [
		{ id: 'find', keys: `${platformModifier} + F`, label: copy.find },
		{ id: 'new-worker', keys: `${platformModifier} + N`, label: copy.newWorker }
	];
}
