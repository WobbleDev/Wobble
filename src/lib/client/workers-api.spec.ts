import { afterEach, describe, expect, it, vi } from 'vitest';
import { jsonResponse } from '#lib/testing/http.ts';
import { saveWorksiteCommitteeGoal } from './configuration-api.ts';

afterEach(() => {
	vi.unstubAllGlobals();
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
