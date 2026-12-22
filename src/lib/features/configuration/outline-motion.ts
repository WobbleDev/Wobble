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

/** Play the 320 ms outline cue wash across one row face, cancelling any prior wash. */
export function washOutlineRow(element: HTMLElement, reduced = false) {
	if (reduced) return;
	for (const animation of element.getAnimations()) {
		if (animation.id === 'outline-wash') animation.cancel();
	}
	element.animate([{ backgroundColor: 'var(--chip)' }, {}], {
		id: 'outline-wash',
		duration: MOTION_MS.slow,
		easing: 'cubic-bezier(.2,.8,.2,1)'
	});
}

/** Scroll only the nearest editor viewport, and only enough to clear a sticky header. */
export function scrollOutlineRowIntoView(row: HTMLElement, reduced = false) {
	const viewport = row.closest<HTMLElement>('[data-scroll-viewport]');
	if (!viewport) return;
	const face = row.firstElementChild instanceof HTMLElement ? row.firstElementChild : row;
	const faceRect = face.getBoundingClientRect();
	const viewportRect = viewport.getBoundingClientRect();
	const stickyOffset =
		Number.parseFloat(getComputedStyle(row).getPropertyValue('--outline-head')) || 0;
	let stickyBottom = viewportRect.top + stickyOffset;
	for (const sticky of viewport.querySelectorAll<HTMLElement>('.sticky')) {
		if (!sticky.contains(row) && sticky.getBoundingClientRect().top <= viewportRect.top + 4) {
			stickyBottom = Math.max(stickyBottom, sticky.getBoundingClientRect().bottom);
		}
	}
	const padding = 8;
	let delta = 0;
	if (faceRect.top < stickyBottom + padding) {
		delta = faceRect.top - (stickyBottom + padding);
	} else if (faceRect.bottom > viewportRect.bottom - padding) {
		delta = faceRect.bottom - (viewportRect.bottom - padding);
	}
	if (delta !== 0) {
		viewport.scrollBy({ top: delta, behavior: reduced ? 'auto' : 'smooth' });
	}
}
