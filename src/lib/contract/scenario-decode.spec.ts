import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { decoderFor } from './decoders.ts';

type ResponseFixture = {
	method: string;
	path: string;
	requestBody: unknown;
	status: number;
	body: unknown;
};

const responses = JSON.parse(
	readFileSync(new URL('../../../contract/fixtures/responses.json', import.meta.url), 'utf8')
) as ResponseFixture[];

describe('response decode', () => {
	it('covers every fixture entry with a matching decoder when declared', () => {
		const failures: string[] = [];
		for (const entry of responses) {
			// An error reply has no data to decode; mock-api.spec.ts compares those.
			if (entry.status >= 400) continue;
			expect(entry.status).toBeGreaterThanOrEqual(200);
			expect(entry.status).toBeLessThanOrEqual(299);

			const decoder = decoderFor(entry.method, entry.path);
			if (decoder === undefined) continue;

			try {
				decoder(entry.body, entry.requestBody);
			} catch (error) {
				const message = error instanceof Error ? error.message : String(error);
				failures.push(`${entry.method} ${entry.path} (${entry.status}): ${message}`);
			}
		}

		expect(failures).toEqual([]);
	});
});
