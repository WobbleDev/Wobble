import { describe, expect, it } from 'vitest';
import { decodeImportResult } from './api-decode.ts';

describe('decoding an import result', () => {
	it('reads the count with each source row against its created id, in order', () => {
		expect(
			decodeImportResult({
				imported: 2,
				created: [
					{ row: 2, id: 'w1' },
					{ row: 5, id: 'w2' }
				]
			})
		).toEqual({
			imported: 2,
			created: [
				{ row: 2, id: 'w1' },
				{ row: 5, id: 'w2' }
			]
		});
	});

	it('refuses a reply whose ids do not match its count', () => {
		expect(() => decodeImportResult({ imported: 2, created: [{ row: 2, id: 'w1' }] })).toThrow();
		expect(() => decodeImportResult({ imported: 1 })).toThrow();
	});
});
