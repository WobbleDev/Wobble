import { afterEach, describe, expect, it, vi } from 'vitest';
import { activeWorksiteHeaderName, jsonInit, requestVoid } from './request-json.ts';
import { jsonResponse } from '#lib/testing/http.ts';

const sendApiRequest = vi.hoisted(() => vi.fn());

vi.mock('./transport.ts', () => ({ sendApiRequest }));

function stubStorage(id: string | null) {
	vi.stubGlobal('localStorage', {
		getItem: () => id,
		setItem: () => undefined,
		removeItem: () => undefined
	});
}

afterEach(() => {
	vi.unstubAllGlobals();
	sendApiRequest.mockReset();
});

describe('jsonInit', () => {
	it('carries the method, the JSON content type and the body serialized once', () => {
		expect(jsonInit('PATCH', { field: 'name', value: 'Ada' })).toEqual({
			method: 'PATCH',
			headers: { 'content-type': 'application/json' },
			body: '{"field":"name","value":"Ada"}'
		});
	});
});

describe('the Active Worksite header', () => {
	it('is left out when no Worksite is stored', async () => {
		stubStorage(null);
		sendApiRequest.mockResolvedValue(jsonResponse({}));

		await requestVoid('/api/dataset', jsonInit('POST', { name: 'Ada' }), () => 'failed');

		expect(sendApiRequest).toHaveBeenCalledWith('/api/dataset', {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: '{"name":"Ada"}'
		});
	});

	it('is added to a record of headers', async () => {
		stubStorage('w1');
		sendApiRequest.mockResolvedValue(jsonResponse({}));

		await requestVoid('/api/settings', jsonInit('PUT', { theme: 'dark' }), () => 'failed');

		expect(sendApiRequest).toHaveBeenCalledWith(
			'/api/settings',
			expect.objectContaining({
				headers: {
					'content-type': 'application/json',
					[activeWorksiteHeaderName]: 'w1'
				}
			})
		);
	});

	it('is added to a Headers object, with the names read in lowercase', async () => {
		stubStorage('w1');
		sendApiRequest.mockResolvedValue(jsonResponse({}));

		await requestVoid(
			'/api/settings',
			{ method: 'PUT', headers: new Headers({ 'Content-Type': 'application/json' }) },
			() => 'failed'
		);

		expect(sendApiRequest).toHaveBeenCalledWith(
			'/api/settings',
			expect.objectContaining({
				headers: {
					'content-type': 'application/json',
					[activeWorksiteHeaderName]: 'w1'
				}
			})
		);
	});

	it('is added to a tuple list of headers', async () => {
		stubStorage('w1');
		sendApiRequest.mockResolvedValue(jsonResponse({}));

		await requestVoid(
			'/api/settings',
			{ method: 'PUT', headers: [['content-type', 'application/json']] },
			() => 'failed'
		);

		expect(sendApiRequest).toHaveBeenCalledWith(
			'/api/settings',
			expect.objectContaining({
				headers: {
					'content-type': 'application/json',
					[activeWorksiteHeaderName]: 'w1'
				}
			})
		);
	});
});
