import { afterEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse, stubStorage } from '#lib/testing/http.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { chooseWorksite, createWorksite, getWorksiteCounts } from './worksite-api.ts';

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('choosing a Worksite', () => {
	it('puts the id and remembers nothing', async () => {
		stubStorage();
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ worksite: { id: 'w1' } }));
		vi.stubGlobal('fetch', fetchMock);

		await chooseWorksite('w1');

		expect(fetchMock).toHaveBeenCalledWith(
			'/api/worksite/active',
			expect.objectContaining({ method: 'PUT', body: JSON.stringify({ id: 'w1' }) })
		);
		expect(readStoredActiveWorksiteId()).toBeNull();
	});
});

describe('creating a Worksite', () => {
	it('posts and resolves', async () => {
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ worksite: { id: 'w2' } }, 201));
		vi.stubGlobal('fetch', fetchMock);

		await expect(createWorksite()).resolves.toBe('w2');
		expect(fetchMock).toHaveBeenCalledWith(
			'/api/worksite',
			expect.objectContaining({ method: 'POST' })
		);
	});

	it('sends the applied template locale when one is given', async () => {
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ worksite: { id: 'w2' } }, 201));
		vi.stubGlobal('fetch', fetchMock);

		await createWorksite('es-419');

		expect(fetchMock).toHaveBeenCalledWith(
			'/api/worksite',
			expect.objectContaining({
				method: 'POST',
				body: JSON.stringify({ templateLocale: 'es-419' })
			})
		);
	});

	it('remembers nothing', async () => {
		stubStorage();
		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(jsonResponse({ worksite: { id: 'w2' } }, 201))
		);

		await createWorksite();

		expect(readStoredActiveWorksiteId()).toBeNull();
	});

	it('surfaces the server message when creation fails', async () => {
		vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse({ message: 'Nope.' }, 400)));

		await expect(createWorksite()).rejects.toThrow('Nope.');
	});
});

describe('Worksite counts', () => {
	it('reads every Worksite count by id', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(
				jsonResponse({
					counts: [
						{ worksiteId: 'a', workers: 3 },
						{ worksiteId: 'b', workers: 0 }
					]
				})
			)
		);

		await expect(getWorksiteCounts()).resolves.toEqual({ a: 3, b: 0 });
	});

	it('refuses a malformed count', async () => {
		vi.stubGlobal(
			'fetch',
			vi.fn().mockResolvedValue(jsonResponse({ counts: [{ worksiteId: 'a', workers: -1 }] }))
		);

		await expect(getWorksiteCounts()).rejects.toThrow('invalid worksite counts');
	});
});
