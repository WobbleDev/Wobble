/**
 * Browser tests and app checks name what the core is asked to do, not where. This table is
 * the one place that knows each action's method and address (the lint rule holds `e2e/` to
 * that). `scripts/check-app.mjs` imports it too, so it imports nothing but types.
 */
import type { APIRequestContext, APIResponse, BrowserContext, Page, Route } from '@playwright/test';

export const calls = {
	listLanguages: 'POST /call',
	addLanguage: 'POST /call',
	saveLanguages: 'POST /call',
	listAgitations: 'POST /call',
	addAgitation: 'POST /call',
	saveAgitations: 'POST /call',

	createWorker: 'POST /call',
	importWorkers: 'POST /call',
	saveWorker: 'POST /call',
	editWorker: 'POST /call',
	deleteWorker: 'POST /call',
	changeWorkers: 'POST /call',
	undo: 'POST /call',

	readDraft: 'POST /call',
	saveDraft: 'POST /call',
	deleteDraft: 'POST /call',
	listViews: 'POST /call',
	createView: 'POST /call',
	changeView: 'POST /call',
	deleteView: 'POST /call',

	saveAttributes: 'PUT /api/attributes',
	// The same address as `saveAttributes`, sent the resolutions too.
	saveConfiguration: 'PUT /api/attributes',
	previewConfiguration: 'POST /api/configuration/preview',
	suggestAbbreviations: 'POST /api/configuration/abbreviations',
	previewMerge: 'POST /api/worker-merge/preview',
	mergeWorkers: 'POST /api/worker-merge',

	loadDataset: 'GET /api/dataset',
	countWorkers: 'GET /api/worksite/counts',
	readWorksite: 'GET /api/worksite',
	createWorksite: 'POST /api/worksite',
	chooseWorksite: 'PUT /api/worksite/active',
	changeWorksite: 'PUT /api/worksite',
	deleteWorksite: 'DELETE /api/worksite',
	readRuntime: 'GET /api/runtime',

	readSettings: 'GET /api/settings',
	saveSettings: 'PUT /api/settings',
	resetSettings: 'DELETE /api/settings',
	backUp: 'POST /api/backup',
	readDataFile: 'GET /api/data-file',

	bootStatus: 'GET /api/boot-status',
	createData: 'POST /api/boot-create',
	unlock: 'POST /api/boot-unlock',
	changePassphrase: 'POST /api/boot-change-passphrase',
	restore: 'POST /api/restore',
	erase: 'POST /api/erase',
	syncStatus: 'GET /api/sync/status',
	sync: 'POST /api/sync',

	// The dev shim's own.
	dropDatabase: 'DELETE /api/shim/database',
	syncFixture: 'POST /api/sync/fixture',
	// An address the core has no route for.
	noSuchAction: 'GET /api/not-a-route'
} as const;

export type CallName = keyof typeof calls;

/** What the tests call the list or the record that a moved vocabulary action takes and answers. */
const movedVocabulary: Partial<Record<CallName, string>> = {
	listLanguages: 'languages',
	addLanguage: 'language',
	saveLanguages: 'languages',
	listAgitations: 'agitations',
	addAgitation: 'agitation',
	saveAgitations: 'agitations'
};

/** Every action served by `POST /call`. */
const movedActions = new Set<CallName>([
	...(Object.keys(movedVocabulary) as CallName[]),
	'createWorker',
	'importWorkers',
	'saveWorker',
	'editWorker',
	'deleteWorker',
	'changeWorkers',
	'undo',
	'readDraft',
	'saveDraft',
	'deleteDraft',
	'listViews',
	'createView',
	'changeView',
	'deleteView'
]);

/** Converts a legacy patch payload into a tagged `WorkerChange`, passing tagged ones through. */
function toWorkerChange(input: unknown): unknown {
	if (typeof input !== 'object' || input === null || 'kind' in input) return input;
	const patch = input as Record<string, unknown>;
	if ('attributeId' in patch) {
		return { kind: 'attribute', attributeId: patch.attributeId, value: patch.value };
	}
	const { field, action, value } = patch;
	const target =
		typeof value === 'object' && value !== null ? (value as Record<string, unknown>) : {};
	if (field === 'assessment') return { kind: 'assessment', value };
	if (field === 'languages') return { kind: 'languages', value };
	if (field === 'agitations') {
		if (action === 'assign') return { kind: 'assignAgitation', agitationId: target.id };
		if (action === 'unassign') return { kind: 'unassignAgitation', agitationId: target.id };
		return { kind: 'agitations', value };
	}
	if (field === 'notes') {
		if (action === 'add') return { kind: 'addNote', text: target.text };
		if (action === 'edit') return { kind: 'editNote', noteId: target.id, text: target.text };
		if (action === 'delete') return { kind: 'deleteNote', noteId: target.id };
	}
	if (field === 'relationships') {
		if (action === 'add') return { kind: 'addRelationship', otherWorkerId: target.id };
		if (action === 'remove') return { kind: 'removeRelationship', otherWorkerId: target.id };
	}
	if (field === 'name' || field === 'email' || field === 'phone') {
		return { kind: 'text', field, value };
	}
	return input;
}

/** Converts a legacy `{ patches }` batch payload into `{ changes }`, passing `{ changes }` through. */
function toChangeWorkers(input: unknown): unknown {
	if (typeof input !== 'object' || input === null || 'changes' in input) return input;
	const body = input as { patches?: unknown };
	if (!Array.isArray(body.patches)) return input;
	return {
		changes: body.patches.map((entry) => {
			const patch = entry as Record<string, unknown>;
			if (patch.delete === true) return { kind: 'delete', id: patch.id };
			const { id, ...rest } = patch;
			return { kind: 'edit', id, change: toWorkerChange(rest) };
		})
	};
}

/** The HTTP status a moved action's error code maps to for existing test assertions. */
function errorStatusFor(code?: string): number {
	if (
		code === 'no_active_worksite' ||
		code === 'undo_expired' ||
		code === 'import_stale_vocabulary' ||
		code === 'view_name_taken'
	) {
		return 409;
	}
	if (code === 'worker_not_found' || code === 'view_not_found') return 404;
	if (code === 'database' || code === 'stored_data_invalid' || code === 'unexpected') return 500;
	return 400;
}

/** The body of a request for this action. */
function bodyOf(name: CallName, input: unknown, params?: CallOptions): unknown {
	switch (name) {
		case 'createWorker':
			return { action: 'createWorker', input: input ?? {} };
		case 'importWorkers':
			return {
				action: 'importWorkers',
				input: Array.isArray(input) ? { contacts: input } : (input ?? {})
			};
		case 'saveWorker':
		case 'saveDraft':
		case 'changeView':
			return {
				action: name,
				input:
					typeof input === 'object' && input !== null
						? { id: params?.id, ...(input as Record<string, unknown>) }
						: input
			};
		case 'editWorker':
			return {
				action: 'editWorker',
				input: { id: params?.id, change: toWorkerChange(input) }
			};
		case 'deleteWorker':
		case 'readDraft':
		case 'deleteDraft':
		case 'deleteView':
			return { action: name, input: { id: params?.id } };
		case 'changeWorkers':
			return { action: 'changeWorkers', input: toChangeWorkers(input) };
		case 'undo':
		case 'listViews':
		case 'createView':
			return { action: name, input: input ?? null };
	}
	const key = movedVocabulary[name];
	if (!key) return input;
	return { action: name, input: Array.isArray(input) ? { [key]: input } : (input ?? null) };
}

/** A moved action's answer as the tests read it: a status, and the value under its key. */
function answerOf(
	name: CallName,
	status: number,
	body: unknown
): { status: number; body: unknown } {
	if (!movedActions.has(name) || status !== 200) return { status, body };
	const reply = body as { value?: unknown; code?: string; message?: string };
	if ('value' in reply) {
		switch (name) {
			case 'createWorker':
				return { status: 201, body: { worker: reply.value } };
			case 'saveWorker':
			case 'editWorker':
				return { status: 200, body: { worker: reply.value } };
			case 'deleteWorker':
			case 'deleteDraft':
				return { status: 200, body: { workerId: reply.value } };
			case 'readDraft':
			case 'saveDraft':
				return { status: 200, body: { draft: reply.value } };
			case 'listViews':
				return { status: 200, body: { views: reply.value } };
			case 'createView':
				return { status: 201, body: { view: reply.value } };
			case 'changeView':
				return { status: 200, body: { view: reply.value } };
			case 'deleteView':
				return { status: 200, body: { viewId: reply.value } };
			case 'changeWorkers':
				return { status: 200, body: {} };
			case 'importWorkers':
			case 'undo':
				return { status: 200, body: reply.value };
		}
		const key = movedVocabulary[name]!;
		return { status: 200, body: { [key]: reply.value } };
	}
	return {
		status: errorStatusFor(reply.code),
		body: { message: reply.message }
	};
}

/** `id` fills the address's `:id`; `query` is what follows its `?`. */
export type CallOptions = { id?: string; query?: string; headers?: Record<string, string> };

/** Where one action is sent. */
export function addressOf(
	name: CallName,
	{ id, query }: CallOptions = {}
): { method: string; path: string } {
	const [method, address] = calls[name].split(' ') as [string, string];
	if (address.includes(':id') && !id) throw new Error(`${name} needs an id.`);
	const path = address.replace(':id', id ?? '');
	return { method, path: query ? `${path}?${query}` : path };
}

/** The part of a URL that says these actions, whatever the method. */
function pattern(names: readonly CallName[], id?: string): RegExp {
	const paths = names.map((name) => {
		const address = calls[name].split(' ')[1] as string;
		return address.replace(':id', id ?? '[^/?#]+');
	});
	return new RegExp(`^[a-z]+://[^/]+(?:${[...new Set(paths)].join('|')})(?:[?#].*)?$`);
}

type Sent = { method(): string; url(): string; postData(): string | null };

/** Whether a request of the page's is this action, for one id if given. */
export function isCall(request: Sent, name: CallName, id?: string): boolean {
	if (!calls[name].startsWith(`${request.method()} `)) return false;
	if (!pattern([name], id).test(request.url())) return false;
	if (!movedActions.has(name)) return true;
	const parsed = JSON.parse(request.postData() ?? '{}') as { action?: unknown; input?: unknown };
	if (parsed?.action !== name) return false;
	if (!id) return true;
	return (
		typeof parsed.input === 'object' &&
		parsed.input !== null &&
		(parsed.input as Record<string, unknown>).id === id
	);
}

/** Whether a request of the page's goes to the core at all. */
export function isCoreRequest(request: Sent): boolean {
	const { pathname } = new URL(request.url());
	return pathname === '/call' || pathname.startsWith('/api/');
}

/** The action a request is, or its method and address if the table has no name for it. */
export function nameOf(request: Sent): string {
	const name = (Object.keys(calls) as CallName[]).find((name) => isCall(request, name));
	return name ?? `${request.method()} ${new URL(request.url()).pathname}`;
}

/** Makes a real call. `input` is sent as it is, so a string can be a malformed body. */
export async function call(
	request: APIRequestContext,
	name: CallName,
	input?: unknown,
	options: CallOptions = {}
): Promise<APIResponse> {
	const { method, path } = addressOf(name, options);
	const response = await request.fetch(path, {
		method,
		data: bodyOf(name, input, options),
		headers: options.headers
	});
	if (!movedActions.has(name)) return response;
	const { status, body } = answerOf(name, response.status(), await response.json());
	return Object.assign(Object.create(response), {
		status: () => status,
		ok: () => status >= 200 && status < 300,
		json: async () => body,
		text: async () => JSON.stringify(body)
	});
}

/** Makes a real call from inside the page, as the app's own code would. */
export async function callInPage<Body = unknown>(
	page: Page,
	name: CallName,
	input?: unknown,
	options: CallOptions = {}
): Promise<{ status: number; body: Body }> {
	const sent = bodyOf(name, input, options);
	const { status, body } = await page.evaluate(
		async ({ method, path, body }) => {
			const headers: Record<string, string> = {};
			if (body !== undefined) headers['content-type'] = 'application/json';
			const response = await fetch(path, { method, headers, body });
			const text = await response.text();
			return { status: response.status, body: (text ? JSON.parse(text) : null) as unknown };
		},
		{
			...addressOf(name, options),
			body: sent === undefined ? undefined : JSON.stringify(sent)
		}
	);
	return answerOf(name, status, body) as { status: number; body: Body };
}

/** The reply to the next time the page does this action. Ask before what sends it. */
export function waitForCall(page: Page, name: CallName, id?: string) {
	return page.waitForResponse((response) => isCall(response.request(), name, id));
}

/**
 * Hands the page's requests for these actions to `handler`, which answers, holds, changes
 * or continues them. A request for another action is left alone.
 */
export function onCall(
	target: Page | BrowserContext,
	names: CallName | CallName[],
	handler: (route: Route) => unknown,
	id?: string
): Promise<unknown> {
	const list = [names].flat();
	return target.route(pattern(list, id), async (route) => {
		if (list.some((name) => isCall(route.request(), name, id))) await handler(route);
		else await route.fallback();
	});
}

/** Removes what `onCall` set for the same actions. */
export function offCall(
	target: Page | BrowserContext,
	names: CallName | CallName[],
	id?: string
): Promise<void> {
	return target.unroute(pattern([names].flat(), id));
}

/** How a refused action answers. */
export type Refusal = { status?: number; code?: string; message?: string };

/** Refuses the next time the page does this action, and leaves the ones after it alone. */
export function failNext(
	page: Page,
	name: CallName,
	{ status = 500, code, message }: Refusal = {}
): Promise<unknown> {
	let failed = false;
	return onCall(page, name, (route) => {
		if (failed) return route.fallback();
		failed = true;
		if (movedActions.has(name)) {
			return route.fulfill({
				status: 200,
				json: { code: code ?? 'unexpected', message: message ?? 'Injected failure' }
			});
		}
		return route.fulfill({ status, json: { message, code } });
	});
}
