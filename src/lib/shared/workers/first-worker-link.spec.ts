import { describe, expect, it, vi } from 'vitest';
import { createFirstWorkerLink, firstWorkerHref } from './first-worker-link.svelte.ts';

function setup(query: string, empty = true) {
	const params = new URLSearchParams(query);
	const requestNewWorker = vi.fn();
	const visit = createFirstWorkerLink({
		replaceUrl: (edit) => edit(params),
		emptyWorksite: () => empty,
		requestNewWorker
	});
	return { params, visit, requestNewWorker };
}

describe('the first Worker link', () => {
	it('opens once and preserves unrelated filters', () => {
		const link = new URL(firstWorkerHref(), 'http://localhost');
		const { visit, params, requestNewWorker } = setup(link.search + '&f=a&f=b');
		visit();
		visit();
		expect(requestNewWorker).toHaveBeenCalledTimes(1);
		expect(params.toString()).toBe('f=a&f=b');
	});

	it('consumes a stale link without opening an editor', () => {
		const { visit, params, requestNewWorker } = setup('add=first', false);
		visit();
		expect(params.has('add')).toBe(false);
		expect(requestNewWorker).not.toHaveBeenCalled();
	});

	it('leaves other actions alone', () => {
		const { visit, params, requestNewWorker } = setup('add=other');
		visit();
		expect(params.get('add')).toBe('other');
		expect(requestNewWorker).not.toHaveBeenCalled();
	});
});
