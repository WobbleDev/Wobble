// @module-tag mapping
import { describe, expect, it, vi } from 'vitest';
import type { SearchResult } from '../map-search-results.ts';
import { createToolbarSearch } from './toolbar-search.svelte.ts';

const drawn: SearchResult = {
	id: 'a',
	name: 'Worker 01',
	assessment: 'Unassessed',
	detail: '',
	hidden: false
};
const hidden = { ...drawn, id: 'b', name: 'Worker 02', hidden: true };

function key(key: string, target?: unknown) {
	return { key, target, preventDefault: vi.fn() } as unknown as KeyboardEvent;
}

function setup(results = [drawn, hidden]) {
	const buttons = results.map(() => ({ focus: vi.fn() }));
	const host = {
		query: () => 'worker',
		results: () => results,
		resultButtons: () => buttons,
		focusSearch: vi.fn(),
		onChooseResult: vi.fn(),
		onOpenResultInWorkers: vi.fn()
	};
	return { search: createToolbarSearch(host), buttons, host };
}

describe('toolbar Worker search', () => {
	it('moves down from the input and stops at the last result', () => {
		const { search, buttons } = setup();
		const down = key('ArrowDown');
		search.searchKey(down);
		expect(down.preventDefault).toHaveBeenCalledOnce();
		expect(buttons[0].focus).toHaveBeenCalledOnce();
		search.resultKey(key('ArrowDown', buttons[0]));
		expect(buttons[1].focus).toHaveBeenCalledOnce();
		search.resultKey(key('ArrowDown', buttons[1]));
		expect(buttons[1].focus).toHaveBeenCalledTimes(2);
	});

	it('moves up through the results and back to the input', () => {
		const { search, buttons, host } = setup();
		search.resultKey(key('ArrowUp', buttons[1]));
		expect(buttons[0].focus).toHaveBeenCalledOnce();
		search.resultKey(key('ArrowUp', buttons[0]));
		expect(host.focusSearch).toHaveBeenCalledOnce();
	});

	it('Escape returns focus before a second Escape dismisses the list until typing resumes', () => {
		const { search, buttons, host } = setup();
		const escape = key('Escape', buttons[1]);
		search.resultKey(escape);
		expect(escape.preventDefault).toHaveBeenCalledOnce();
		expect(host.focusSearch).toHaveBeenCalledOnce();
		expect(search.resultsOpen).toBe(true);

		const dismiss = key('Escape');
		search.searchKey(dismiss);
		expect(dismiss.preventDefault).toHaveBeenCalledOnce();
		expect(search.resultsOpen).toBe(false);
		search.searchKey(key('ArrowDown'));
		expect(buttons[0].focus).not.toHaveBeenCalled();
		search.openResults();
		expect(search.resultsOpen).toBe(true);
	});

	it('opens a hidden Worker in Workers and closes the list', () => {
		const { search, host } = setup();
		search.choose(hidden);
		expect(search.resultsOpen).toBe(false);
		expect(host.onOpenResultInWorkers).toHaveBeenCalledWith(hidden.id);
		expect(host.onChooseResult).not.toHaveBeenCalled();
	});

	it('selects a drawn Worker on the map and closes the list', () => {
		const { search, host } = setup();
		search.choose(drawn);
		expect(search.resultsOpen).toBe(false);
		expect(host.onChooseResult).toHaveBeenCalledWith(drawn.id);
		expect(host.onOpenResultInWorkers).not.toHaveBeenCalled();
	});

	it('leaves ArrowDown to the input when there are no results', () => {
		const { search } = setup([]);
		const down = key('ArrowDown');
		search.searchKey(down);
		expect(down.preventDefault).not.toHaveBeenCalled();
	});
});
