/**
 * Pure bulk-edit preview model for the Workers table's bulk menus (4.18).
 * Computes exact member counts that would actually change before any write runs.
 */

export type BulkMembershipState = 'all' | 'some' | 'none';

export type MultiPreviewAction = 'none' | 'add' | 'remove';

export type MultiPreviewState = {
	kind: 'unchanged' | 'mixed' | 'add' | 'remove';
	/** How many selected workers would actually gain or lose this value. */
	count: number;
};

/**
 * Cycles the staged intent for a multi-value option:
 * - mixed ('some'): none -> add -> remove -> none (original)
 * - 'none': none -> add -> none (original)
 * - 'all': none -> remove -> none (original)
 */
export function nextMultiPreviewAction(
	membership: BulkMembershipState,
	current: MultiPreviewAction
): MultiPreviewAction {
	if (membership === 'some') {
		if (current === 'none') return 'add';
		if (current === 'add') return 'remove';
		return 'none';
	}
	if (membership === 'none') {
		return current === 'add' ? 'none' : 'add';
	}
	return current === 'remove' ? 'none' : 'remove';
}

/** Computes the exact label state and changing-worker count for one multi-value option. */
export function multiPreviewState(
	heldCount: number,
	totalCount: number,
	action: MultiPreviewAction
): MultiPreviewState {
	if (totalCount === 0) return { kind: 'unchanged', count: 0 };
	if (action === 'add') {
		const gains = totalCount - heldCount;
		return gains > 0 ? { kind: 'add', count: gains } : { kind: 'unchanged', count: 0 };
	}
	if (action === 'remove') {
		return heldCount > 0 ? { kind: 'remove', count: heldCount } : { kind: 'unchanged', count: 0 };
	}
	return heldCount > 0 && heldCount < totalCount
		? { kind: 'mixed', count: 0 }
		: { kind: 'unchanged', count: 0 };
}

export type SingleChoicePreview = {
	/** Workers currently holding this option who would lose it. */
	losses: number;
	/** Workers who would gain this option. */
	gains: number;
	/** Whether the staged target changes at least one worker. */
	hasChange: boolean;
};

/** Computes prior losses and new gains for staging one single-choice option value. */
export function singleChoicePreview(
	heldByValue: readonly string[],
	targetValue: string,
	optionValue: string
): SingleChoicePreview {
	const hasChange = heldByValue.some((held) => held !== targetValue);
	if (!hasChange) return { losses: 0, gains: 0, hasChange: false };

	if (optionValue === targetValue) {
		const gains = heldByValue.filter((held) => held !== targetValue).length;
		return { losses: 0, gains, hasChange };
	}
	const losses = heldByValue.filter((held) => held === optionValue).length;
	return { losses, gains: 0, hasChange };
}

/**
 * Snapshot key for the selected IDs and their baseline values for one field.
 * If this changes while a preview is staged, the preview is stale and must be invalidated.
 */
export function previewBaselineKey(
	selectedIds: readonly string[],
	values: readonly string[]
): string {
	return `${selectedIds.join('\0')}|${values.join('\0')}`;
}
