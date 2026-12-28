import {
	chooseAbbreviationLabels,
	type AbbreviationLabelEntry
} from '#lib/shared/text/abbreviation-label.ts';
import { GROUP_GAP_PX } from './paging/agitations-card.svelte.ts';

type HeaderHost = {
	/** Every value of the grouping, whether or not a Worker holds it, so counts never rename one. */
	values: () => readonly AbbreviationLabelEntry[];
	locale: () => string;
	allLabel: () => string;
	largestGroup: () => number;
	/** How many columns share a page's width: a lone page's own columns, else a full page's. */
	columnsPerPage: () => number;
};

function twoLineWidth(name: string, measure: (value: string) => number) {
	const middle = name.length / 2;
	const left = name.lastIndexOf(' ', Math.floor(middle));
	const right = name.indexOf(' ', Math.ceil(middle));
	let width = measure(name);
	for (const space of [left, right]) {
		if (space < 0) continue;
		width = Math.min(
			width,
			Math.max(measure(name.slice(0, space)), measure(name.slice(space + 1)))
		);
	}
	return width;
}

/** The ten-digit minimum a column's label may take: the width every page count is made at. */
const MINIMUM_BUDGET_SAMPLE = '0000000000';

/** Minimum horizontal gap (flex gap + breathing room) between the inline title/help pair and the All column. */
export const INLINE_TITLE_CLEARANCE_PX = 8;

/**
 * Decide whether the localized Agitations heading and help button fit inside the
 * name column beside the All header. Both inputs are independent of whether the
 * heading is currently stacked or inline, preventing layout flip-flop.
 */
export function titleFitsInlineTrack(nameTrackWidth: number, titleFootprint: number): boolean {
	if (nameTrackWidth <= 0 || titleFootprint <= 0) return true;
	return titleFootprint + INLINE_TITLE_CLEARANCE_PX <= nameTrackWidth;
}

/**
 * Font measurement and the complete value set stay independent of rendered pages. Columns
 * per page are counted at the ten-digit minimum budget; each page then shares its spare width
 * among its columns and the labels are chosen again against that larger budget, so a label
 * never adds a page.
 */
export function createAgitationsHeaders(host: HeaderHost) {
	let measure = $state<(label: string) => number>((label) => [...label].length);
	let availableWidth = $state(160);
	let inlineTitle = $state(true);
	const minimumBudget = $derived(measure(MINIMUM_BUDGET_SAMPLE));
	const labels = $derived(
		chooseAbbreviationLabels(host.values(), {
			measure,
			budget: minimumBudget,
			reserved: [host.allLabel()]
		})
	);
	// The rendered header separates the label from its count with a flex gap,
	// not a space character: th px-1 adds 8px around the pair and the inline-flex
	// gap-1 adds 4px between them, hence the 12px chrome beside the measured text.
	const countWidth = $derived(measure(`(${host.largestGroup()})`));
	const width = $derived(Math.max(0, ...[...labels.values()].map(measure)) + countWidth + 12);
	// Every column of a page is as wide as the page's columns share out, whatever it holds.
	const pageBudget = $derived(
		Math.max(
			minimumBudget,
			availableWidth / Math.max(1, host.columnsPerPage()) - GROUP_GAP_PX - countWidth - 12
		)
	);
	// With room to share across columns, use a second line before
	// shortening a name. Never let the label add a page.
	const pageLabels = $derived(
		chooseAbbreviationLabels(host.values(), {
			measure:
				host.columnsPerPage() > 1 && pageBudget > minimumBudget
					? (name) => twoLineWidth(name, measure)
					: measure,
			budget: pageBudget,
			reserved: [host.allLabel()]
		})
	);

	function observe(scroller: HTMLElement | undefined, titleElement?: HTMLElement): () => void {
		if (!scroller) return () => {};
		const context = document.createElement('canvas').getContext('2d');
		let stopped = false;
		function refresh() {
			if (stopped || !scroller) return;
			const headers = scroller.querySelectorAll(':scope > table thead th');
			const sample = headers[2];
			if (!sample || !context) return;
			const style = getComputedStyle(sample);
			context.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`;
			const tracking = parseFloat(style.letterSpacing) || 0;
			const segmenter = new Intl.Segmenter(host.locale(), { granularity: 'grapheme' });
			measure = (label) => {
				const rendered = label.toLocaleUpperCase(host.locale());
				return (
					context.measureText(rendered).width + [...segmenter.segment(rendered)].length * tracking
				);
			};
			const chrome = [...headers]
				.slice(0, 2)
				.reduce((sum, cell) => sum + cell.getBoundingClientRect().width, 0);
			availableWidth = Math.max(1, scroller.clientWidth - chrome - 16);
			if (titleElement && headers[0] && headers[1]) {
				const scrollerRect = scroller.getBoundingClientRect();
				const totalRect = headers[1].getBoundingClientRect();
				const nameTrackWidth =
					totalRect.left > scrollerRect.left
						? totalRect.left - scrollerRect.left
						: headers[0].getBoundingClientRect().width;
				const heading = titleElement.querySelector<HTMLElement>('[data-agitations-title]');
				const help = titleElement.querySelector<HTMLElement>('[data-agitations-help]');
				const titleFootprint =
					(heading?.scrollWidth ?? 0) + (help?.getBoundingClientRect().width ?? 0);
				inlineTitle = titleFitsInlineTrack(nameTrackWidth, titleFootprint);
			}
		}
		refresh();
		void document.fonts.ready.then(refresh);
		const resize = new ResizeObserver(refresh);
		resize.observe(scroller);
		const settings = new MutationObserver(refresh);
		settings.observe(document.documentElement, { attributes: true });
		return () => {
			stopped = true;
			resize.disconnect();
			settings.disconnect();
		};
	}

	return {
		get labels() {
			return labels;
		},
		get pageLabels() {
			return pageLabels;
		},
		get width() {
			return width;
		},
		get availableWidth() {
			return availableWidth;
		},
		get inlineTitle() {
			return inlineTitle;
		},
		observe
	};
}
