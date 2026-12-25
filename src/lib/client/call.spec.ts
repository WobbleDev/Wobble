import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { applyAppLocale } from '#lib/i18n/locale.ts';
import { jsonResponse } from '#lib/testing/http.ts';
import { isDesktopApp } from './call.ts';
import { core } from './generated/core.ts';

const invoke = vi.hoisted(() => vi.fn());
vi.mock('@tauri-apps/api/core', () => ({ invoke }));

/** Makes the page look like the desktop app's. */
const inDesktopApp = () => vi.stubGlobal('window', { __TAURI_INTERNALS__: {} });

afterEach(() => {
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
		inDesktopApp();
		applyAppLocale('es-419');
		onTestFinished(() => void applyAppLocale('en'));
		vi.stubGlobal('localStorage', { getItem: () => 'ws-1' });
		vi.stubGlobal('fetch', vi.fn());
		invoke.mockResolvedValue({ value: { id: 'a1', text: 'Pay' }, edit: 1 });

		await expect(core.addAgitation({ text: 'Pay' })).resolves.toMatchObject({ edit: 1 });
		expect(invoke).toHaveBeenCalledWith('call', {
			request: {
				action: 'addAgitation',
				input: { text: 'Pay' },
				worksite: 'ws-1',
				locale: 'es-419'
			}
		});
		expect(fetch).not.toHaveBeenCalled();
	});

	it('lets options.worksite override the stored Active Worksite', async () => {
		vi.stubGlobal('localStorage', { getItem: () => 'ws-stored' });
		const fetchMock = vi
			.fn()
			.mockResolvedValueOnce(jsonResponse({ value: 'w1', edit: null }))
			.mockResolvedValueOnce(jsonResponse({ value: null, edit: null }));
		vi.stubGlobal('fetch', fetchMock);

		await core.deleteDraft({ id: 'w1' }, { worksite: 'ws-pinned' });
		await core.readDraft({ id: 'w1' }, { worksite: null });

		expect(JSON.parse(fetchMock.mock.calls[0][1].body).worksite).toBe('ws-pinned');
		expect(JSON.parse(fetchMock.mock.calls[1][1].body).worksite).toBeNull();
	});

	it('hands on the details of a failure, and refuses a reply that is neither', async () => {
		inDesktopApp();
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
});

it('asks whether this is the desktop app by the internals Tauri leaves on the window', () => {
	expect(isDesktopApp()).toBe(false);
	vi.stubGlobal('window', {});
	expect(isDesktopApp()).toBe(false);
	inDesktopApp();
	expect(isDesktopApp()).toBe(true);
});
