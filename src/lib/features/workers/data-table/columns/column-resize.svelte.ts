import { resizeColumns, type ColumnMeasurement } from './column-resize.ts';

type Measurement = { columns: ColumnMeasurement[]; frame: number; edge: number };
type Host = {
	measure: (id: string) => Measurement | null;
};

export function measureColumns(viewport: HTMLElement | null, id: string): Measurement | null {
	const table = viewport?.querySelector('table');
	if (!table || !viewport) return null;
	const rem = parseFloat(getComputedStyle(document.documentElement).fontSize);
	const frame = table.parentElement?.clientWidth ?? viewport.clientWidth;
	let edge = 0;
	const columns = Array.from(table.querySelectorAll<HTMLElement>('th[data-column-id]'), (cell) => {
		const key = cell.dataset.columnId!;
		const { right, width } = cell.getBoundingClientRect();
		if (key === id) edge = right - viewport.getBoundingClientRect().left;
		const floor = parseFloat(cell.dataset.resizeMin ?? '') || (key === 'name' ? 7 : 6);
		return { id: key, width, min: Math.min(width, floor * rem) };
	});
	return { columns, frame, edge };
}

// Name stays pinned and is the sole Tab stop for resizing. Other handles
// are reachable from it in the current visible order, even after a reorder.
function focusAdjacentHandle(from: HTMLElement, direction: number) {
	const row = from.closest('tr');
	if (!row) return;
	const handles = Array.from(row.querySelectorAll<HTMLButtonElement>('.resize-handle'));
	const index = handles.findIndex((handle) => handle === from);
	const next = handles[index + direction];
	if (!next) return;
	next.focus({ preventScroll: true });
	next.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

/** Manual widths live only until the frame or visible columns change. Every
 * move reads the original gesture snapshot, so a reversal always lands exactly. */
export function createColumnResize(host: Host) {
	type Sizes = ReturnType<typeof resizeColumns>;
	let sizes = $state.raw<Sizes>(null);
	let drag = $state.raw<{ id: string; x: number; start: Measurement; before: Sizes } | null>(null);
	let guide = $state<number | null>(null);

	function begin(id: string, x: number) {
		const start = host.measure(id);
		if (!start) return;
		drag = { id, x, start, before: sizes };
		guide = start.edge;
	}
	function move(x: number) {
		if (!drag) return;
		const { id, start } = drag;
		sizes = resizeColumns(start.columns, id, x - drag.x, start.frame);
		guide = start.edge + (sizes?.change ?? 0);
	}
	function finish(cancel = false) {
		if (cancel && drag) sizes = drag.before;
		drag = null;
		guide = null;
	}
	function reset() {
		finish();
		sizes = null;
	}
	function keydown(event: KeyboardEvent, id: string) {
		if (event.altKey || event.metaKey || event.ctrlKey) return;
		if (event.key === 'Escape' && drag) finish(true);
		else if (event.key === 'ArrowLeft' || event.key === 'ArrowRight') {
			const direction = event.key === 'ArrowLeft' ? -1 : 1;
			if (event.shiftKey) {
				focusAdjacentHandle(event.currentTarget as HTMLElement, direction);
			} else {
				begin(id, 0);
				move(direction * 16);
				finish();
			}
		} else if (event.key === 'Home') reset();
		else return;
		event.preventDefault();
	}
	return {
		begin,
		move,
		finish,
		reset,
		keydown,
		get active() {
			return drag?.id;
		},
		get guide() {
			return guide;
		},
		get sizes() {
			return sizes;
		}
	};
}
