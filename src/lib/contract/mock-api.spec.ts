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
const replies = JSON.parse(
	readFileSync(new URL('../../../contract/fixtures/responses.json', import.meta.url), 'utf8')
) as ResponseFixture[];

const responses = replies.filter((reply) => reply.status < 400);
const refusals = replies.filter((reply) => reply.status >= 400);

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

/** `PATCH /api/workers/{id}` names one route for every edit, so its field tells them apart. */
function exampleName({ method, path, requestBody }: ResponseFixture): string {
	if (method !== 'PATCH') return `${method} ${path}`;
	const { field = 'attributeId' } = requestBody as { field?: string };
	return `PATCH /api/workers/{id} ${field}`;
}

/** The examples the mock must answer. It may answer 599 to any other. */
const supported = [
	'GET /api/worksite/counts',
	'GET /api/worksite',
	'GET /api/views',
	'GET /api/dataset',
	'GET /api/settings',
	'PUT /api/settings',
	'DELETE /api/settings',
	'GET /api/auto-backup',
	'GET /api/runtime',
	'GET /api/data-file',
	'GET /api/sync/status',
	'GET /api/sync/account',
	'POST /api/workers',
	'GET /api/worker-drafts/new',
	'POST /api/agitations',
	'POST /api/languages',
	'POST /api/configuration/abbreviations',
	'PATCH /api/workers/{id} attributeId',
	'PATCH /api/workers/{id} assessment',
	'POST /api/undo'
];

/** Refusals the mock cannot meet: its database is always unlocked and of this version. */
const databaseStates = ['database_locked', 'database_version_too_new'];

const edits = responses.filter((example) => example.method === 'PATCH');

/** An Attribute as the core held it when it recorded the edits, with the answer they choose. */
function recordedAttributes() {
	const dataset = responses.find((example) => example.path === '/api/dataset');
	const { attributes } = dataset!.body as { attributes: { id: string; options: unknown[] }[] };
	return attributes.map((attribute) => {
		const chosen = edits
			.map((edit) => edit.requestBody as { attributeId?: string; value: string })
			.find((body) => body.attributeId === attribute.id);
		if (!chosen) return attribute;
		return { ...attribute, options: [{ id: chosen.value, value: 'Nursing' }] };
	});
}

/**
 * A mock holding what the core held when it recorded `example`, with the example's path and
 * reply in the mock's own Worker id.
 */
function arrange(example: ResponseFixture) {
	const backend = createMockBackend();
	if (example.path === '/api/undo') {
		// The core recorded the Undo of the first edit it was asked about.
		const { worker } = backend.handle('POST', '/api/workers', { name: 'Ada Lovelace' }).body as {
			worker: { id: string };
		};
		backend.handle('PATCH', `/api/workers/${worker.id}`, { field: 'name', value: 'Ada Byron' });
	}
	if (example.method !== 'PATCH') return { backend, path: example.path, core: example.body };
	const { worker: recorded, ...rest } = example.body as { worker: { id: string; name: string } };
	backend.handle('PUT', '/api/attributes', recordedAttributes());
	const { worker } = backend.handle('POST', '/api/workers', { name: recorded.name }).body as {
		worker: { id: string };
	};
	const path = `/api/workers/${worker.id}`;
	for (const earlier of edits.slice(0, edits.indexOf(example))) {
		backend.handle('PATCH', path, earlier.requestBody);
	}
	return { backend, path, core: { ...rest, worker: { ...recorded, id: worker.id } } };
}

describe('the ui suite mock backend', () => {
	it('answers every request it models with the status and shape of the Rust core', () => {
		const modelled: string[] = [];
		const differences: string[] = [];
		for (const example of responses) {
			const { backend, path, core } = arrange(example);
			const reply = backend.handle(example.method, path, example.requestBody);
			if (reply.status === 599) continue;
			const name = exampleName(example);
			modelled.push(name);
			if (reply.status !== example.status) {
				differences.push(`${name} is ${reply.status}, not ${example.status}`);
			}
			differences.push(...shapeDifferences(core, reply.body, name));
		}
		expect(differences).toEqual([]);
		expect(supported.filter((name) => !modelled.includes(name))).toEqual([]);
	});

	it('saves Worker edits as the core does', () => {
		for (const example of edits) {
			const { backend, path, core } = arrange(example);
			const reply = backend.handle('PATCH', path, example.requestBody);
			expect({ status: reply.status, body: reply.body }).toEqual({
				status: example.status,
				body: core
			});
			expect(reply.headers).toHaveProperty('x-wobble-edit');
			const { workers } = backend.handle('GET', '/api/dataset').body as { workers: unknown[] };
			expect(workers).toEqual([(core as { worker: unknown }).worker]);
		}
		expect(edits.map(exampleName)).toEqual(supported.filter((name) => name.startsWith('PATCH')));
	});

	it('refuses what the core refuses, with the same status, code and message', () => {
		const compared: string[] = [];
		for (const example of refusals) {
			const { code } = example.body as { code: string };
			if (databaseStates.includes(code)) continue;
			const backend = createMockBackend();
			let { path } = example;
			// Every refusal but "not found" is about a Worker that exists.
			if (path.startsWith('/api/workers/') && code !== 'worker_not_found') {
				const added = backend.handle('POST', '/api/workers', { name: 'Ada Lovelace' }).body as {
					worker: { id: string };
				};
				path = `/api/workers/${added.worker.id}`;
			}
			const reply = backend.handle(example.method, path, example.requestBody);
			if (reply.status === 599) continue;
			compared.push(code);
			expect(reply, code).toEqual({ status: example.status, body: example.body });
		}
		expect(compared).toEqual([
			'invalid_worker',
			'undo_expired',
			'assessment_changed',
			'worker_not_found'
		]);
	});

	it('refuses an Attribute edit that also names a field, as the core does', () => {
		const attribute = edits.find((edit) => exampleName(edit).endsWith('attributeId'))!;
		const { backend, path } = arrange(attribute);
		const body = { field: 'attribute', ...(attribute.requestBody as object) };
		expect(backend.handle('PATCH', path, body)).toEqual({
			status: 400,
			body: { code: 'invalid_worker', message: 'Request must include an attribute ID and value.' }
		});
	});

	it('puts back what an edit changed, and leaves a newer value, as the core does', () => {
		const backend = createMockBackend();
		const { worker } = backend.handle('POST', '/api/workers', { name: 'Ada Lovelace' }).body as {
			worker: { id: string };
		};
		const rename = (value: string) => {
			const patch = { field: 'name', value };
			const { headers } = backend.handle('PATCH', `/api/workers/${worker.id}`, patch);
			return Number(headers?.['x-wobble-edit']);
		};
		const names = () => {
			const { workers } = backend.handle('GET', '/api/dataset').body as {
				workers: { name: string }[];
			};
			return workers.map(({ name }) => name);
		};
		const undo = (edit: number) => backend.handle('POST', '/api/undo', { edit }).body;

		const first = rename('Ada First');
		const second = rename('Ada Second');
		expect(undo(first)).toEqual({ restored: 0, kept: 1 });
		expect(names()).toEqual(['Ada Second']);
		expect(undo(second)).toEqual({ restored: 1, kept: 0 });
		expect(names()).toEqual(['Ada First']);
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
