import { afterEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '#lib/testing/http.ts';
import { saveConfigurationAttributes, saveWorksiteCommitteeGoal } from './configuration-api.ts';

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('saving the Configuration with its attribute move resolutions', () => {
	it('sends each acknowledged attribute move in the resolutions of the Save body', async () => {
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({}));
		vi.stubGlobal('fetch', fetchMock);

		await saveConfigurationAttributes({
			attributes: [],
			base: 'base-1',
			resolutions: {
				removedAnswers: [],
				removedAttributes: [],
				cardinality: [],
				attributeMoves: [{ sourceAttributeId: 'dept', answerId: 'packing' }],
				modeChanges: []
			}
		});

		const [path, init] = fetchMock.mock.calls[0];
		expect(path).toBe('/api/attributes');
		expect(JSON.parse(init.body).resolutions).toEqual({
			removedAnswers: [],
			removedAttributes: [],
			cardinality: [],
			attributeMoves: [{ sourceAttributeId: 'dept', answerId: 'packing' }],
			modeChanges: []
		});
	});
});

describe('saving the committee coverage goal', () => {
	it('puts the target to the worksite endpoint', async () => {
		const fetchMock = vi.fn().mockResolvedValue(jsonResponse({ worksite: {} }));
		vi.stubGlobal('fetch', fetchMock);

		await expect(saveWorksiteCommitteeGoal(12)).resolves.toBeUndefined();
		expect(fetchMock).toHaveBeenCalledWith(
			'/api/worksite',
			expect.objectContaining({ method: 'PUT', body: JSON.stringify({ committeeGoal: 12 }) })
		);
	});
});
