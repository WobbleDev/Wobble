/**
 * How the Workers table fits its frame: whether it overflows (and is scrolled to the end),
 * and the shrink factor `--workers-table-t` that squeezes the columns between their
 * minimum and preferred sums. The table component renders the style this builds.
 */
import { tick } from 'svelte';
import {
	NO_GROW_SHARE_REM,
	shrinkFactor,
	workersTableWidth,
	workersVisibleRem
} from './workers-table-width.ts';

/** One visible column, as far as its width is concerned. */
export type FitColumn = {
	id: string;
	width?: string;
	minWidth?: string;
	grow?: boolean;
};

/** What the fit reads from the table. */
export type WorkersColumnFitHost = {
	/** The scroll viewport the table lives in. */
	viewport: () => HTMLElement | null;
	/** The visible leaf columns, left to right. */
	columns: () => readonly FitColumn[];
	/** The Name column's width, in rem, when the viewport names none. */
	nameRem: () => number;
};

/**
 * The preferred and minimum widths of the visible columns, in px. Name is sized by
 * `namePx`; other columns count only when they state a `rem` width.
 */
export function columnWidthsPx(
	columns: readonly FitColumn[],
	namePx: number,
	rootFont: number
): { minPx: number; prefPx: number } {
	let prefRem = 0;
	let minRem = 0;
	let hasName = false;
	for (const column of columns) {
		if (column.id === 'name') {
			hasName = true;
			continue;
		}
		const width = column.width;
		if (!width?.endsWith('rem')) continue;
		const pref = parseFloat(width);
		const min = column.minWidth?.endsWith('rem') ? parseFloat(column.minWidth) : pref;
		prefRem += pref;
		minRem += min;
	}
	return {
		minPx: minRem * rootFont + (hasName ? namePx : 0),
		prefPx: prefRem * rootFont + (hasName ? namePx : 0)
	};
}

/** The Name column's width in px: the viewport's custom property, else the measured fallback. */
export function namePxFrom(rawName: string, fallbackRem: number, rootFont: number): number {
	let namePx = fallbackRem * rootFont;
	if (rawName.endsWith('rem')) namePx = parseFloat(rawName) * rootFont;
	else if (rawName.endsWith('px')) namePx = parseFloat(rawName);
	return namePx;
}

/** The table's inline style: its width, the spare width, and the shrink factor. */
export function workersTableStyleFor(
	columns: readonly FitColumn[],
	frameFit: number,
	slackPx = 0
): string {
	const { contentRem, minRem, growRem } = workersVisibleRem(columns);
	const ids = columns.map((column) => column.id);
	// A percentage inside a fixed-layout cell's max() can discard the entire
	// declaration. Use the measured spare pixels even when the table fits.
	const slack = `${Math.max(0, slackPx)}px`;
	return `width: ${workersTableWidth(ids, contentRem, minRem)}; --workers-table-slack: ${slack}; --workers-table-grow-rem: ${growRem || NO_GROW_SHARE_REM}; --workers-table-t: ${frameFit};`;
}

export function tableFrameWidth(viewport: {
	readonly clientWidth: number;
	querySelector(selector: string): { readonly clientWidth: number } | null;
}): number {
	return viewport.querySelector('[data-table-viewport]')?.clientWidth ?? viewport.clientWidth;
}

/** Call during component init: it registers effects. */
export function createWorkersColumnFit(host: WorkersColumnFitHost) {
	/**
	 * The table floors at its columns' minimum sum and rests at the preferred
	 * sum; between them the columns shrink with `--workers-table-t` (0..1). Above the
	 * preferred sum the growing columns share the spare width as before.
	 */
	let frameFit = $state(1);
	/** Spare px above the preferred sum, shared by the growing columns. */
	let slackPx = $state(0);
	/** Overflow cues: the table is wider than its frame, and whether it is scrolled to the end. */
	let overflowing = $state(false);
	let scrolledToEnd = $state(true);

	const style = $derived(workersTableStyleFor(host.columns(), frameFit, slackPx));

	let lastGutter = 0;

	function measureOverflow() {
		const viewport = host.viewport();
		if (!viewport) return;
		const viewportStyle = getComputedStyle(viewport);
		// `scrollWidth` covers the whole padding box, so the scrollbar's gutter counts
		// towards reaching the end even though `clientWidth` leaves it out. Without it a
		// classic scrollbar (macOS "Always", Linux) keeps the fade up at the far right.
		const border =
			(parseFloat(viewportStyle.borderLeftWidth) || 0) +
			(parseFloat(viewportStyle.borderRightWidth) || 0);
		lastGutter = Math.max(0, viewport.offsetWidth - viewport.clientWidth - border);
		overflowing = viewport.scrollWidth > viewport.clientWidth + 1;
		scrolledToEnd =
			viewport.scrollLeft + viewport.clientWidth + lastGutter >= viewport.scrollWidth - 1;
		const rootFont = parseFloat(getComputedStyle(document.documentElement).fontSize);
		if (!(rootFont > 0)) return;
		const rawName = viewportStyle.getPropertyValue('--workers-table-name-w').trim();
		const namePx = namePxFrom(rawName, host.nameRem(), rootFont);
		const { minPx, prefPx } = columnWidthsPx(host.columns(), namePx, rootFont);
		// The table container keeps the full frame width when the record card
		// covers part of it. Fit against that width, scroll against the visible part.
		const frameWidth = tableFrameWidth(viewport);
		const next = shrinkFactor(frameWidth, minPx, prefPx);
		if (next !== frameFit) frameFit = next;
		const nextSlack = Math.max(0, frameWidth - prefPx);
		if (nextSlack !== slackPx) slackPx = nextSlack;
	}

	function updateScrollEnd(viewport: HTMLElement) {
		scrolledToEnd =
			viewport.scrollLeft + viewport.clientWidth + lastGutter >= viewport.scrollWidth - 1;
	}

	$effect(() => {
		const viewport = host.viewport();
		if (!viewport) return;
		// Reflowing the headings can resize the observed table. Let this resize
		// notification finish before changing its geometry again.
		let pending = 0;
		let scrollPending = 0;
		const observer = new ResizeObserver(() => {
			if (pending) return;
			pending = requestAnimationFrame(() => {
				pending = 0;
				measureOverflow();
			});
		});
		observer.observe(viewport);
		const tableElement = viewport.querySelector('table');
		if (tableElement) observer.observe(tableElement);
		// Vertical scrolling cannot change either cue, and reading scrollWidth forces layout.
		let lastScrollLeft = viewport.scrollLeft;
		const onScroll = () => {
			if (viewport.scrollLeft === lastScrollLeft) return;
			lastScrollLeft = viewport.scrollLeft;
			if (scrollPending) return;
			scrollPending = requestAnimationFrame(() => {
				scrollPending = 0;
				updateScrollEnd(viewport);
			});
		};
		viewport.addEventListener('scroll', onScroll, { passive: true });
		measureOverflow();
		return () => {
			observer.disconnect();
			cancelAnimationFrame(pending);
			cancelAnimationFrame(scrollPending);
			viewport.removeEventListener('scroll', onScroll);
		};
	});

	// A wider preferred sum with the same frame and table width still moves `t`:
	// re-measure when the columns behind it change, not only on resize.
	$effect(() => {
		const widths = host
			.columns()
			.map((column) => [column.id, column.width, column.minWidth].join(':'))
			.join();
		void widths;
		void host.nameRem();
		void tick().then(measureOverflow);
	});

	return {
		get style() {
			return style;
		},
		get shrinking() {
			return frameFit < 1;
		},
		get overflowing() {
			return overflowing;
		},
		get scrolledToEnd() {
			return scrolledToEnd;
		}
	};
}
