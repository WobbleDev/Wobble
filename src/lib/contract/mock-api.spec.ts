import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { createMockBackend } from '../../../e2e/mock-api.ts';

type ResponseFixture = {
	method: string;
	path: string;
	requestBody: unknown;
	status: number;
	body: unknown;
};

/** Replies captured from the Rust core (`contract_responses.rs`). */
const responses = JSON.parse(
	readFileSync(new URL('../../../contract/fixtures/responses.json', import.meta.url), 'utf8')
) as ResponseFixture[];

const isObject = (value: unknown): value is Record<string, unknown> =>
	typeof value === 'object' && value !== null && !Array.isArray(value);

/** Where a mock reply's keys and value types differ from the core's. Null matches any type. */
function shapeDifferences(core: unknown, mock: unknown, at: string): string[] {
	if (core === null || mock === null) return [];
	if (Array.isArray(core) && Array.isArray(mock)) {
		return core.length > 0 && mock.length > 0 ? shapeDifferences(core[0], mock[0], `${at}[0]`) : [];
	}
	if (isObject(core) && isObject(mock)) {
		// Worker answers are keyed by generated Attribute ids, which never match across backends.
		if (at.endsWith('.attributes')) return [];
		return [...new Set([...Object.keys(core), ...Object.keys(mock)])].flatMap((key) => {
			if (!(key in mock)) return [`${at}.${key} is missing from the mock`];
			if (!(key in core)) return [`${at}.${key} is not in the core's reply`];
			return shapeDifferences(core[key], mock[key], `${at}.${key}`);
		});
	}
	const same = typeof core === typeof mock && Array.isArray(core) === Array.isArray(mock);
	return same ? [] : [`${at} has another type`];
}

describe('the ui suite mock backend', () => {
	it('answers every request it models with the status and shape of the Rust core', () => {
		const modelled: string[] = [];
		const differences: string[] = [];
		for (const { method, path, requestBody, status, body } of responses) {
			const reply = createMockBackend().handle(method, path, requestBody);
			if (reply.status === 599) continue;
			const name = `${method} ${path}`;
			modelled.push(name);
			if (reply.status !== status) differences.push(`${name} is ${reply.status}, not ${status}`);
			differences.push(...shapeDifferences(body, reply.body, name));
		}
		expect(differences).toEqual([]);
		expect(modelled).toContain('GET /api/dataset');
		expect(modelled).toContain('POST /api/workers');
	});

	it('refuses writes it does not model instead of reporting success', () => {
		const backend = createMockBackend();
		const created = backend.handle('POST', '/api/workers', { name: 'Ada Lovelace' }).body as {
			worker: { id: string };
		};
		const patch = { field: 'nickname', value: 'Ada' };
		expect(backend.handle('PATCH', `/api/workers/${created.worker.id}`, patch).status).toBe(599);
		expect(backend.handle('PUT', '/api/settings', { colour: 'red' }).status).toBe(599);
	});

	it('replies with copies that later writes do not change', () => {
		const backend = createMockBackend();
		const before = backend.handle('GET', '/api/dataset').body as { workers: unknown[] };
		backend.handle('POST', '/api/workers', { name: 'Ada Lovelace' });
		expect(before.workers).toEqual([]);
	});
});
