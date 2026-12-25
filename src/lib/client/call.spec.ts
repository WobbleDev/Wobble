import { afterEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '#lib/testing/http.ts';
import { core } from './generated/core.ts';
import { initApiTransport } from './transport.ts';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

afterEach(() => {
	initApiTransport('http');
	vi.unstubAllGlobals();
	invoke.mockReset();
});

describe('an action', () => {
	it('posts its name and input, and answers the value', async () => {
		const agitation = { id: 'a1', text: 'Closed on Sundays' };
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ value: agitation, edit: 3 }));
		vi.stubGlobal('fetch', fetchMock);

		await expect(core.addAgitation({ text: 'Closed on Sundays' })).resolves.toEqual({
			value: agitation,
			edit: 3
		});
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

	it('sends the chosen Worksite and the language through the desktop shell', async () => {
		initApiTransport('tauri');
		vi.stubGlobal('localStorage', { getItem: () => 'ws-1' });
		vi.stubGlobal('fetch', vi.fn());
		invoke.mockResolvedValue({ value: { id: 'a1', text: 'Pay' }, edit: 1 });

		await expect(core.addAgitation({ text: 'Pay' })).resolves.toMatchObject({ edit: 1 });
		expect(invoke).toHaveBeenCalledWith('call', {
			request: {
				action: 'addAgitation',
				input: { text: 'Pay' },
				worksite: 'ws-1',
				locale: 'en'
			}
		});
		expect(fetch).not.toHaveBeenCalled();
	});

	it('hands on the details of a failure, and refuses a reply that is neither', async () => {
		initApiTransport('tauri');
		invoke.mockResolvedValueOnce({ code: 'changed', message: 'No.', details: { now: 2 } });
		await expect(core.listLanguages(null)).rejects.toMatchObject({ details: { now: 2 } });

		invoke.mockResolvedValueOnce({ message: 'No.' });
		await expect(core.listLanguages(null)).rejects.toThrow('invalid response');
	});

	it('sends an explicit worksite override without touching stored selection', async () => {
		const storage = {
			getItem: vi.fn(() => 'ws-stored'),
			setItem: vi.fn(),
			removeItem: vi.fn()
		};
		vi.stubGlobal('localStorage', storage);
		const fetchMock = vi
			.fn()
			.mockResolvedValueOnce(jsonResponse({ value: [], edit: null }))
			.mockResolvedValueOnce(jsonResponse({ value: [], edit: null }));
		vi.stubGlobal('fetch', fetchMock);

		await core.listLanguages(null, { worksite: 'ws-other' });
		expect(JSON.parse(fetchMock.mock.calls[0][1].body).worksite).toBe('ws-other');

		await core.listLanguages(null, { worksite: null });
		expect(JSON.parse(fetchMock.mock.calls[1][1].body).worksite).toBeNull();
		expect(storage.setItem).not.toHaveBeenCalled();
	});

	it('preserves HTTP error status for coded and empty/non-JSON bodies', async () => {
		const fetchMock = vi
			.fn()
			.mockResolvedValueOnce(jsonResponse({ code: 'unavailable', message: 'Down.' }, 503))
			.mockResolvedValueOnce(new Response('', { status: 503 }))
			.mockResolvedValueOnce(new Response('not json', { status: 502 }))
			.mockResolvedValueOnce(jsonResponse({ message: 'Bad gateway.' }, 502))
			.mockResolvedValueOnce(jsonResponse({ value: [], edit: null }, 500));
		vi.stubGlobal('fetch', fetchMock);

		await expect(core.listLanguages(null)).rejects.toMatchObject({
			status: 503,
			code: 'unavailable',
			message: 'Down.'
		});
		await expect(core.listLanguages(null)).rejects.toMatchObject({
			status: 503,
			message: 'Request failed (HTTP 503).'
		});
		await expect(core.listLanguages(null)).rejects.toMatchObject({
			status: 502,
			message: 'Request failed (HTTP 502).'
		});
		await expect(core.listLanguages(null)).rejects.toMatchObject({
			status: 502,
			message: 'Bad gateway.'
		});
		await expect(core.listLanguages(null)).rejects.toMatchObject({
			status: 500,
			message: 'Request failed (HTTP 500).'
		});
	});
});
