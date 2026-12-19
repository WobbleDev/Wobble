import { MOTION_MS } from '#lib/shell/motion-tokens.ts';

/** Snapshot just the row faces. Moving a parent treeitem would also move its
 * children twice and the absolutely positioned detail pane with them. */
export function snapshotOutline(tree: HTMLElement) {
	const bounds = tree.getBoundingClientRect();
	const rows = Array.from(
		tree.querySelectorAll<HTMLElement>('[data-row-id] > div:first-child'),
		(element) => {
			const row = element.parentElement!;
			const box = element.getBoundingClientRect();
			return {
				id: row.dataset.rowId!,
				element,
				parent: row.dataset.parentRowId,
				x: box.left - bounds.left,
				y: box.top - bounds.top
			};
		}
	);
	return new Map(rows.map((row) => [row.id, row]));
}

/** Measure the new layout before playing any of the moves. */
export function animateOutline(tree: HTMLElement, before: ReturnType<typeof snapshotOutline>) {
	const rows = snapshotOutline(tree);
	for (const row of rows.values()) {
		const previous = before.get(row.id);
		const added = !previous;
		const dx = previous ? previous.x - row.x : 0;
		const dy = previous ? previous.y - row.y : 0;
		const changedParent = previous && previous.parent !== row.parent;
		if (!added && !changedParent && !dx && !dy) continue;
		const focus = changedParent || added || row.element.contains(document.activeElement);
		row.element.animate(
			[
				{ translate: `${dx}px ${dy}px`, ...(focus ? { backgroundColor: 'var(--chip)' } : {}) },
				{ translate: '0 0' }
			],
			{ id: 'outline-move', duration: MOTION_MS.slow, easing: 'cubic-bezier(.2,.8,.2,1)' }
		);
	}
}
