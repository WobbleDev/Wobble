import { afterEach, describe, expect, it, vi } from 'vitest';
import { stubStorage } from '#lib/testing/http.ts';
import { readStoredActiveWorksiteId, storeActiveWorksiteId } from './active-worksite-storage.ts';

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('remembering the Active Worksite', () => {
	it('round-trips a stored id and forgets it when given null', () => {
		stubStorage();
		expect(readStoredActiveWorksiteId()).toBeNull();

		storeActiveWorksiteId('ws-2');
		expect(readStoredActiveWorksiteId()).toBe('ws-2');

		storeActiveWorksiteId(null);
		expect(readStoredActiveWorksiteId()).toBeNull();
	});

	it('keeps no memory where storage is unavailable', () => {
		vi.stubGlobal('localStorage', undefined);

		expect(readStoredActiveWorksiteId()).toBeNull();
		expect(() => storeActiveWorksiteId('ws-2')).not.toThrow();
	});
});
