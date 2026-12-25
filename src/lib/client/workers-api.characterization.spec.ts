/**
 * Pins the wire contract of the Worksite calls that still go to an address: the method, path
 * and JSON body each one sends, and the plain-words message it throws when the core refuses
 * without one.
 * Synthetic names only; `fetch` is the scripted stub from `#lib/testing/http.ts`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';
import { scriptFetch } from '#lib/testing/http.ts';
import { attributeWrites, deleteWorksite, saveWorksiteName } from './configuration-api.ts';

afterEach(() => vi.unstubAllGlobals());

type Case = {
	name: string;
	call: () => Promise<unknown>;
	method: string;
	path: string;
	body: unknown;
	refused: string;
};

// A refusal with no message of its own reads as the call's own fallback sentence.
const cases: Case[] = [
	{
		name: 'deleteWorksite',
		call: () => deleteWorksite(),
		method: 'DELETE',
		path: '/api/worksite',
		body: undefined,
		refused: 'Could not delete the worksite (HTTP 500).'
	},
	{
		name: 'saveWorksiteName',
		call: () => saveWorksiteName('Harbour Depot'),
		method: 'PUT',
		path: '/api/worksite',
		body: { name: 'Harbour Depot' },
		refused: 'Could not save the worksite name (HTTP 500).'
	}
];

describe('Worksite wire contract', () => {
	it.each(cases)('$name sends its method, path and body', async (testCase) => {
		const route = `${testCase.method} ${testCase.path}`;
		const { calls } = scriptFetch({
			[route]: () => ({ body: {} })
		});
		// The reply shape does not matter here: a decoder may reject it after the request went out.
		await testCase.call().catch(() => undefined);
		expect(calls).toHaveLength(1);
		expect(calls[0]).toEqual({
			method: testCase.method,
			path: testCase.path,
			body: testCase.body
		});
	});

	it.each(cases)('$name reads a message-less refusal as its own sentence', async (testCase) => {
		scriptFetch({ [`${testCase.method} ${testCase.path}`]: () => ({ status: 500, body: {} }) });
		await expect(testCase.call()).rejects.toThrow(testCase.refused);
	});

	it.each(cases)('$name shows the core message when the refusal carries one', async (testCase) => {
		scriptFetch({
			[`${testCase.method} ${testCase.path}`]: () => ({
				status: 409,
				body: { message: 'Core says no.' }
			})
		});
		await expect(testCase.call()).rejects.toThrow('Core says no.');
	});
});

describe('attributeWrites', () => {
	it('renames answers to options and keeps merge markers and order', () => {
		expect(
			attributeWrites([
				{
					id: 'dept',
					name: 'Department',
					kind: 'tag',
					answers: [{ id: 'a', value: 'A' }, { id: 'b', value: 'B', mergedInto: 'a' } as never]
				}
			])
		).toEqual([
			{
				id: 'dept',
				name: 'Department',
				kind: 'tag',
				options: [
					{ id: 'a', value: 'A' },
					{ id: 'b', value: 'B', mergedInto: 'a' }
				]
			}
		]);
		expect(attributeWrites([])).toEqual([]);
	});
});
