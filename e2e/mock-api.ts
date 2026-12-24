import { randomUUID } from 'node:crypto';
import type { APIRequestContext } from '@playwright/test';
import { defaultAppSettings, type AppSettings } from '../src/lib/shared/app/app-settings.ts';
import { isAbbreviation } from '../src/lib/shared/text/abbreviation.ts';
import type { AssessmentOption } from '../src/lib/client/generated/AssessmentOption.ts';
import type { Agitation } from '../src/lib/client/generated/Agitation.ts';
import { assessmentOptions } from '../src/lib/domain-vocabulary.ts';
import type { DatasetReply } from '../src/lib/client/generated/DatasetReply.ts';
import type { Language } from '../src/lib/client/generated/Language.ts';
import type { RuntimeReply } from '../src/lib/client/generated/RuntimeReply.ts';
import type { SavedView } from '../src/lib/client/generated/SavedView.ts';
import type { StoredAnswer } from '../src/lib/client/generated/StoredAnswer.ts';
import type { Worker } from '../src/lib/client/generated/Worker.ts';
import type { WorkerAttributeDefinition } from '../src/lib/client/generated/WorkerAttributeDefinition.ts';
import type { Worksite } from '../src/lib/client/generated/Worksite.ts';

type MockResponse = { status: number; body: unknown; headers?: Record<string, string> };

/**
 * What an edit did to one Worker, which is what its Undo puts back: one value changed, or,
 * with no `key`, the Worker added.
 */
type Change = { id: string; key?: keyof Worker; before?: unknown; after: unknown };

export type MockBackend = {
	worksite: Worksite;
	handle(method: string, rawUrl: string, body?: unknown, worksiteId?: string): MockResponse;
};

function defaultAttributes(newId: () => string): WorkerAttributeDefinition[] {
	return [
		{ id: newId(), name: 'Department', kind: 'category', options: [] },
		{ id: newId(), name: 'Role', kind: 'category', options: [] },
		{ id: newId(), name: 'Shifts', kind: 'tag', options: [] }
	];
}

function fallbackAbbreviation(value: string): string {
	const trimmed = value.trim();
	if (isAbbreviation(trimmed)) return trimmed;
	const cut = [...trimmed].slice(0, 9).join('');
	return cut.length > 0 ? `${cut}…` : '?';
}

function defaultAnswers(raw: unknown, newId: () => string): StoredAnswer[] {
	if (!Array.isArray(raw)) return [];
	return raw.map((entry) => {
		const item = (entry ?? {}) as Partial<StoredAnswer> & { id?: string; value?: string };
		const value = typeof item.value === 'string' ? item.value : String(entry);
		return {
			id: typeof item.id === 'string' && item.id.length > 0 ? item.id : newId(),
			value,
			...(item.parentId ? { parentId: item.parentId } : {}),
			...(item.mode ? { mode: item.mode } : {}),
			abbreviation:
				typeof item.abbreviation === 'string' && isAbbreviation(item.abbreviation)
					? item.abbreviation
					: fallbackAbbreviation(value),
			abbreviationOrigin: item.abbreviationOrigin ?? 'generated'
		};
	});
}

function normalizeAssessment(value: unknown): AssessmentOption {
	return assessmentOptions.includes(value as AssessmentOption)
		? (value as AssessmentOption)
		: 'Unassessed';
}

function makeWorker(
	input: Record<string, unknown>,
	attributes: readonly WorkerAttributeDefinition[],
	newId: () => string
): Worker {
	const rawAttrs =
		input.attributes && typeof input.attributes === 'object' && !Array.isArray(input.attributes)
			? (input.attributes as Record<string, string | string[]>)
			: {};
	const normalizedAttrs: Record<string, string | string[]> = {};
	for (const attr of attributes) {
		const val = rawAttrs[attr.id];
		if (attr.kind === 'tag') {
			normalizedAttrs[attr.id] = Array.isArray(val) ? [...val] : [];
		} else {
			normalizedAttrs[attr.id] = typeof val === 'string' ? val : '';
		}
	}
	return {
		id: newId(),
		name: typeof input.name === 'string' ? input.name : 'A Worker',
		email: typeof input.email === 'string' ? input.email : '',
		phone: typeof input.phone === 'string' ? input.phone : '',
		assessment: normalizeAssessment(input.assessment),
		attributes: normalizedAttrs,
		agitations: Array.isArray(input.agitations) ? [...(input.agitations as string[])] : [],
		languages: Array.isArray(input.languages) ? [...(input.languages as string[])] : [],
		relationships: Array.isArray(input.relationships) ? [...(input.relationships as string[])] : [],
		notes: Array.isArray(input.notes) ? [...(input.notes as Worker['notes'])] : []
	};
}

function syncRelationships(workers: Worker[], subject: Worker, nextIds: string[]): void {
	const unique = [...new Set(nextIds.filter((id) => id !== subject.id))];
	const valid = new Set(workers.map((w) => w.id));
	const filtered = unique.filter((id) => valid.has(id));
	const prevSet = new Set(subject.relationships);
	const nextSet = new Set(filtered);
	subject.relationships = filtered;
	for (const peer of workers) {
		if (peer.id === subject.id) continue;
		if (nextSet.has(peer.id) && !peer.relationships.includes(subject.id)) {
			peer.relationships.push(subject.id);
		} else if (prevSet.has(peer.id) && !nextSet.has(peer.id)) {
			peer.relationships = peer.relationships.filter((id) => id !== subject.id);
		}
	}
}

/** A request the mock does not model. The `ui` fixtures fail any test that makes one. */
function unhandled(request: string): MockResponse {
	return { status: 599, body: { message: `Unhandled mock API request: ${request}` } };
}

/**
 * Stateful in-memory backend for the fast `ui` Playwright suite. Replaces `e2e/recordings/`
 * without starting Rust or `wobble-dev-shim`. Pass `newId` to make its ids repeatable.
 */
export function createMockBackend(newId: () => string = randomUUID): MockBackend {
	const worksite: Worksite = {
		id: newId(),
		name: 'My Worksite',
		committeeGoal: 5
	};
	let attributes: WorkerAttributeDefinition[] = defaultAttributes(newId);
	let agitations: Agitation[] = [];
	const languages: Language[] = [];
	const workers: Worker[] = [];
	const views: SavedView[] = [];
	let settings: AppSettings = { ...defaultAppSettings };

	const edits = new Map<number, Change[]>();
	let lastEdit = 0;
	const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

	/** Numbers a Worker edit as the core does, remembering what it changed for `/api/undo`. */
	const remembered = (edit: () => MockResponse): MockResponse => {
		const stored = structuredClone(workers);
		const reply = edit();
		if (reply.status >= 300) return reply;
		const changes = workers.flatMap((worker): Change[] => {
			const before = stored.find((other) => other.id === worker.id);
			if (!before) return [{ id: worker.id, after: worker }];
			return (Object.keys(worker) as (keyof Worker)[])
				.filter((key) => !same(before[key], worker[key]))
				.map((key) => ({ id: worker.id, key, before: before[key], after: worker[key] }));
		});
		if (changes.length === 0) return reply;
		edits.set(++lastEdit, structuredClone(changes));
		return { ...reply, headers: { 'x-wobble-edit': String(lastEdit) } };
	};

	/** Puts an edit back unless something newer is stored, all of it or none. */
	const undo = (edit: unknown): MockResponse => {
		const changes = typeof edit === 'number' ? edits.get(edit) : undefined;
		if (!changes) {
			const message = 'This edit can no longer be undone.';
			return { status: 409, body: { message, code: 'undo_expired' } };
		}
		edits.delete(edit as number);
		const held = changes.map((change) => ({
			change,
			worker: workers.find((worker) => worker.id === change.id)
		}));
		const now = (worker: Worker, key?: keyof Worker) => (key ? worker[key] : worker);
		if (
			!held.every(({ change, worker }) => worker && same(now(worker, change.key), change.after))
		) {
			return { status: 200, body: { restored: 0, kept: 1 } };
		}
		for (const { change, worker } of held) {
			if (change.key) Object.assign(worker!, { [change.key]: change.before });
			else workers.splice(workers.indexOf(worker!), 1);
		}
		return { status: 200, body: { restored: 1, kept: 0 } };
	};

	const dataset = (): DatasetReply => ({
		workers,
		attributes,
		agitations,
		languages,
		worksite,
		worksites: [worksite],
		settings
	});

	const handle = (
		methodRaw: string,
		rawUrl: string,
		body?: unknown,
		worksiteId?: string
	): MockResponse => {
		const method = methodRaw.toUpperCase();
		const url = new URL(rawUrl, 'http://127.0.0.1');
		const path = url.pathname;
		const payload =
			body && typeof body === 'object' && !Array.isArray(body)
				? (body as Record<string, unknown>)
				: undefined;

		if (method === 'GET' && path === '/api/boot-status') {
			return {
				status: 200,
				body: {
					state: 'open',
					firstRun: false,
					encrypted: true,
					legacyPlaintext: false,
					markerPending: false,
					keyRotationPending: false,
					conversionPending: false,
					dataPath: '/mock/wobble.sqlite',
					recoveryPath: null
				}
			};
		}
		if (method === 'GET' && path === '/api/worksite') {
			return { status: 200, body: { worksite } };
		}
		if (method === 'PUT' && path === '/api/worksite') {
			if (typeof payload?.name === 'string' && payload.name.trim()) {
				worksite.name = payload.name.trim();
			}
			if (typeof payload?.committeeGoal === 'number') {
				worksite.committeeGoal = payload.committeeGoal;
			}
			return { status: 200, body: { worksite } };
		}
		if (method === 'GET' && path === '/api/worksite/counts') {
			return {
				status: 200,
				body: { counts: [{ worksiteId: worksite.id, workers: workers.length }] }
			};
		}
		if (method === 'GET' && path === '/api/dataset') {
			return { status: 200, body: dataset() };
		}
		if (method === 'GET' && path === '/api/settings') {
			return { status: 200, body: { settings } };
		}
		if (method === 'PUT' && path === '/api/settings') {
			if (!payload || Object.keys(payload).some((key) => !(key in defaultAppSettings))) {
				return unhandled(`${method} ${path} with an unknown setting`);
			}
			settings = { ...settings, ...(payload as Partial<AppSettings>) };
			return { status: 200, body: { settings } };
		}
		if (method === 'DELETE' && path === '/api/settings') {
			settings = { ...defaultAppSettings };
			return { status: 200, body: { settings } };
		}
		if (method === 'GET' && path === '/api/views') {
			return { status: 200, body: { views } };
		}
		if (method === 'GET' && path === '/api/sync/status') {
			return {
				status: 200,
				body: {
					worksiteId: worksiteId ?? worksite.id,
					mode: 'off',
					lifecycleState: 'active',
					epoch: 0,
					lastSyncedAt: null,
					deviceId: null,
					deviceName: null,
					peers: [],
					revokedPeers: [],
					invites: [],
					confirmed: [],
					queued: 0,
					missingHistory: false,
					confirmedAt: null,
					uploadedAt: null,
					review: null,
					needsSetup: false,
					needsUpdate: false,
					conflictBranches: [],
					pending: false,
					retrying: false
				}
			};
		}
		if (method === 'GET' && path === '/api/sync/account') {
			return {
				status: 200,
				body: {
					configured: false,
					accountId: null,
					email: null,
					deviceName: null,
					worksites: []
				}
			};
		}
		if (method === 'GET' && path === '/api/auto-backup') {
			return {
				status: 200,
				body: {
					autoBackup: {
						available: true,
						enabled: false,
						frequency: 'daily',
						lastBackupAt: null,
						failure: null
					}
				}
			};
		}
		if (method === 'GET' && path === '/api/runtime') {
			return {
				status: 200,
				body: {
					appVersion: '0.0.1',
					build: 'wobble-core 0.0.1 (mock)',
					platform: 'macOS · Apple silicon',
					schemaVersion: 31
				} satisfies RuntimeReply
			};
		}
		if (method === 'GET' && path === '/api/data-file') {
			return {
				status: 200,
				body: { path: '/mock/wobble.sqlite', sizeBytes: 4096, modifiedAt: null }
			};
		}
		if (method === 'GET' && path.startsWith('/api/worker-drafts/')) {
			return { status: 200, body: { draft: null } };
		}
		if (method === 'PUT' && path === '/api/attributes') {
			const list = Array.isArray(body) ? body : (payload?.attributes as unknown[]);
			if (Array.isArray(list)) {
				attributes = list.map((raw) => {
					const item = raw as Record<string, unknown>;
					return {
						id: typeof item.id === 'string' && item.id.length > 0 ? item.id : newId(),
						name: typeof item.name === 'string' ? item.name : 'Attribute',
						kind: item.kind === 'tag' ? 'tag' : 'category',
						options: defaultAnswers(item.options, newId)
					};
				});
				for (const worker of workers) {
					const next: Record<string, string | string[]> = {};
					for (const attr of attributes) {
						const prev = worker.attributes[attr.id];
						next[attr.id] =
							attr.kind === 'tag'
								? Array.isArray(prev)
									? prev
									: []
								: typeof prev === 'string'
									? prev
									: '';
					}
					worker.attributes = next;
				}
			}
			return { status: 200, body: { attributes } };
		}
		if (method === 'POST' && path === '/api/configuration/abbreviations') {
			const attrs = Array.isArray(payload?.attributes) ? payload.attributes : [];
			const abbreviations = attrs.flatMap((raw) => {
				const attr = raw as { id?: string; options?: { id?: string; value?: string }[] };
				return (attr.options ?? []).map((opt) => ({
					attributeId: attr.id ?? '',
					answerId: opt.id ?? '',
					abbreviation: fallbackAbbreviation(opt.value ?? ''),
					origin: 'generated'
				}));
			});
			return { status: 200, body: { abbreviations } };
		}
		if (method === 'GET' && path === '/api/agitations') {
			return { status: 200, body: { agitations } };
		}
		if (method === 'POST' && path === '/api/agitations') {
			const text = typeof payload?.text === 'string' ? payload.text.trim() : 'Agitation';
			const agitation: Agitation = { id: newId(), text };
			agitations.push(agitation);
			return { status: 200, body: { agitation, created: true } };
		}
		if (method === 'PUT' && path === '/api/agitations') {
			if (Array.isArray(body)) {
				agitations = body.map((raw) => {
					const item = raw as { id?: string; text?: string };
					return {
						id: typeof item.id === 'string' && item.id.length > 0 ? item.id : newId(),
						text: typeof item.text === 'string' ? item.text : ''
					};
				});
			}
			return { status: 200, body: { agitations } };
		}
		if (method === 'POST' && path === '/api/languages') {
			const name = typeof payload?.name === 'string' ? payload.name.trim() : 'Language';
			const language: Language = { id: newId(), name };
			languages.push(language);
			return { status: 200, body: { language, created: true } };
		}
		if (method === 'POST' && path === '/api/workers') {
			if (Array.isArray(body)) {
				const created = body.map((row, idx) => {
					const worker = makeWorker(row as Record<string, unknown>, attributes, newId);
					workers.push(worker);
					if (Array.isArray((row as Record<string, unknown>).relationships)) {
						syncRelationships(
							workers,
							worker,
							(row as Record<string, unknown>).relationships as string[]
						);
					}
					return { row: idx + 1, id: worker.id };
				});
				return { status: 201, body: { imported: created.length, created } };
			}
			return remembered(() => {
				const worker = makeWorker(payload ?? {}, attributes, newId);
				workers.push(worker);
				if (Array.isArray(payload?.relationships)) {
					syncRelationships(workers, worker, payload.relationships as string[]);
				}
				return { status: 201, body: { worker } };
			});
		}
		if (method === 'POST' && path === '/api/undo') {
			return undo(payload?.edit);
		}
		if (path.startsWith('/api/workers/')) {
			const id = path.slice('/api/workers/'.length);
			const worker = workers.find((w) => w.id === id);
			if (!worker) {
				return { status: 404, body: { message: 'Worker not found.', code: 'worker_not_found' } };
			}
			if (method === 'PUT' && payload) {
				return remembered(() => {
					if (typeof payload.name === 'string') worker.name = payload.name;
					if (typeof payload.email === 'string') worker.email = payload.email;
					if (typeof payload.phone === 'string') worker.phone = payload.phone;
					if (typeof payload.assessment === 'string') {
						worker.assessment = normalizeAssessment(payload.assessment);
					}
					if (payload.attributes && typeof payload.attributes === 'object') {
						worker.attributes = {
							...worker.attributes,
							...(payload.attributes as Record<string, string | string[]>)
						};
					}
					if (Array.isArray(payload.agitations))
						worker.agitations = [...(payload.agitations as string[])];
					if (Array.isArray(payload.languages))
						worker.languages = [...(payload.languages as string[])];
					if (Array.isArray(payload.notes)) worker.notes = [...(payload.notes as Worker['notes'])];
					if (Array.isArray(payload.relationships)) {
						syncRelationships(workers, worker, payload.relationships as string[]);
					}
					return { status: 200, body: { worker } };
				});
			}
			if (method === 'PATCH' && payload) {
				return remembered(() => {
					if (payload.field === 'assessment' && typeof payload.value === 'string') {
						const previousAssessment = worker.assessment;
						if (payload.expected !== undefined && payload.expected !== previousAssessment) {
							return {
								status: 409,
								body: {
									message: 'The assessment is not the expected one.',
									code: 'assessment_changed'
								}
							};
						}
						worker.assessment = normalizeAssessment(payload.value);
						return { status: 200, body: { worker, previousAssessment } };
					} else if (
						(payload.field === 'name' || payload.field === 'email' || payload.field === 'phone') &&
						typeof payload.value === 'string'
					) {
						worker[payload.field] = payload.value;
					} else if (payload.field === 'agitations' && Array.isArray(payload.value)) {
						worker.agitations = [...(payload.value as string[])];
					} else if (payload.field === 'languages' && Array.isArray(payload.value)) {
						worker.languages = [...(payload.value as string[])];
					} else if (
						(payload.field === 'relationship' || payload.field === 'relationships') &&
						(typeof payload.targetId === 'string' ||
							typeof (payload.value as { id?: unknown } | undefined)?.id === 'string')
					) {
						const targetId =
							typeof payload.targetId === 'string'
								? payload.targetId
								: (payload.value as { id: string }).id;
						const next =
							payload.action === 'remove'
								? worker.relationships.filter((rel) => rel !== targetId)
								: [...worker.relationships, targetId];
						syncRelationships(workers, worker, next);
					} else if (typeof payload.attributeId === 'string' && 'value' in payload) {
						// The core takes exactly `{ attributeId, value }`, and refuses `field` beside them.
						if (Object.keys(payload).some((key) => key !== 'attributeId' && key !== 'value')) {
							const message = 'Request must include an attribute ID and value.';
							return { status: 400, body: { message, code: 'invalid_worker' } };
						}
						worker.attributes[payload.attributeId] = payload.value as string | string[];
					} else {
						return unhandled(`${method} ${path} for field ${String(payload.field)}`);
					}
					return { status: 200, body: { worker } };
				});
			}
			if (method === 'DELETE') {
				const idx = workers.findIndex((w) => w.id === id);
				workers.splice(idx, 1);
				for (const peer of workers) {
					peer.relationships = peer.relationships.filter((rel) => rel !== id);
				}
				return { status: 200, body: { deleted: true } };
			}
		}

		return unhandled(`${method} ${path}`);
	};

	return {
		worksite,
		// A reply is a copy, as it is over HTTP, so later writes never change one a spec still holds.
		handle: (...args) => structuredClone(handle(...args))
	};
}

/** Playwright `APIRequestContext` adapter backed by `createMockBackend()`. */
export function createMockRequest(backend: MockBackend): APIRequestContext {
	const send =
		(method: string) => async (url: string, options?: { data?: unknown; method?: string }) => {
			const res = backend.handle(options?.method ?? method, url, options?.data);
			return {
				ok: () => res.status < 400,
				status: () => res.status,
				statusText: () => (res.status < 400 ? 'OK' : 'MockError'),
				text: async () => JSON.stringify(res.body),
				json: async () => res.body,
				headers: () => ({ 'content-type': 'application/json', ...res.headers })
			};
		};
	return {
		get: send('GET'),
		post: send('POST'),
		put: send('PUT'),
		patch: send('PATCH'),
		delete: send('DELETE'),
		fetch: (url: string, options?: { data?: unknown; method?: string }) =>
			send((options?.method ?? 'GET').toUpperCase())(url, options),
		head: send('HEAD'),
		dispose: async () => undefined
	} as unknown as APIRequestContext;
}
