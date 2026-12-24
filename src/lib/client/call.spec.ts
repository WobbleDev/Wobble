import { afterEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '#lib/testing/http.ts';
import { core } from './generated/core.ts';

afterEach(() => vi.unstubAllGlobals());

describe('an action', () => {
	it('posts its name and input, and answers the value', async () => {
		const agitation = { id: 'a1', text: 'Closed on Sundays' };
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ value: agitation, edit: 3 }));
		vi.stubGlobal('fetch', fetchMock);

		await expect(core.addAgitation({ text: 'Closed on Sundays' })).resolves.toEqual(agitation);
		const [path, init] = fetchMock.mock.calls[0];
		expect(path).toBe('/call');
		expect(JSON.parse(init.body)).toMatchObject({
			action: 'addAgitation',
			input: { text: 'Closed on Sundays' },
			worksite: null
		});
	});

	it('throws the code and message of a failure', async () => {
		const failure = { code: 'agitation_empty', message: 'Nope.' };
		vi.stubGlobal('fetch', vi.fn().mockResolvedValue(jsonResponse(failure)));

		await expect(core.addAgitation({ text: ' ' })).rejects.toMatchObject(failure);
	});
});
