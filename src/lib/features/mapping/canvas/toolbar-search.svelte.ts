/** Keyboard focus and selection in the toolbar's Worker search. */
import type { SearchResult } from '../map-search-results.ts';

export type ToolbarSearchHost = {
	query: () => string;
	results: () => readonly SearchResult[];
	resultButtons: () => Pick<HTMLElement, 'focus'>[];
	focusSearch: () => void;
	onChooseResult: (workerId: string) => void;
	onOpenResultInWorkers: (workerId: string) => void;
};

export function createToolbarSearch(host: ToolbarSearchHost) {
	/** The result list shows while the search has text and the organizer has not chosen or dismissed it. */
	let resultsOpen = $state(true);

	function searchKey(event: KeyboardEvent) {
		if (event.key === 'ArrowDown' && resultsOpen && host.results().length > 0) {
			event.preventDefault();
			host.resultButtons()[0]?.focus();
		} else if (event.key === 'Escape' && host.query() && resultsOpen) {
			event.preventDefault();
			resultsOpen = false;
		}
	}

	function resultKey(event: KeyboardEvent) {
		const items = host.resultButtons();
		const at = items.indexOf(event.target as HTMLElement);
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			items[Math.min(at + 1, items.length - 1)]?.focus();
		} else if (event.key === 'ArrowUp') {
			event.preventDefault();
			if (at <= 0) host.focusSearch();
			else items[at - 1]?.focus();
		} else if (event.key === 'Escape') {
			event.preventDefault();
			host.focusSearch();
		}
	}

	function choose(result: SearchResult) {
		resultsOpen = false;
		if (result.hidden) host.onOpenResultInWorkers(result.id);
		else host.onChooseResult(result.id);
	}

	return {
		get resultsOpen() {
			return resultsOpen;
		},
		openResults() {
			resultsOpen = true;
		},
		closeResults() {
			resultsOpen = false;
		},
		searchKey,
		resultKey,
		choose
	};
}
