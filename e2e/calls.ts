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

	saveAttributes: 'POST /call',
	saveConfiguration: 'POST /call',
	previewConfiguration: 'POST /call',
	suggestAbbreviations: 'POST /call',
	previewMerge: 'POST /call',
	mergeWorkers: 'POST /call',

	loadDataset: 'POST /call',
	countWorkers: 'POST /call',
	createWorksite: 'POST /call',
	chooseWorksite: 'POST /call',
	changeWorksite: 'POST /call',
	deleteWorksite: 'POST /call',
	readRuntime: 'POST /call',

	readSettings: 'POST /call',
	saveSettings: 'POST /call',
	resetSettings: 'POST /call',
	backUp: 'POST /call',
	readAutoBackup: 'POST /call',
	changeAutoBackup: 'POST /call',
	runAutoBackup: 'POST /call',
	readDataFile: 'POST /call',
	readLogs: 'POST /call',

	bootStatus: 'POST /call',
	createData: 'POST /call',
	unlock: 'POST /call',
	changePassphrase: 'POST /call',
	restore: 'POST /call',
	erase: 'POST /call',
	syncAccount: 'POST /call',
	syncStatus: 'POST /call',
	sync: 'POST /call',

	// The dev shim's own.
	dropDatabase: 'DELETE /api/shim/database',
	syncFixture: 'POST /api/sync/fixture',
	// An address the core has no route for.
	noSuchAction: 'GET /api/not-a-route'
} as const;

export type CallName = keyof typeof calls;

/** Whether this action goes through `POST /call`. */
const isMoved = (name: CallName): boolean => calls[name] === 'POST /call';

/** What the tests call the list or the record that a moved action takes and answers. */
const moved: Partial<Record<CallName, string>> = {
	createWorker: 'worker',
	saveWorker: 'worker',
	editWorker: 'worker',
	deleteWorker: 'workerId',
	listLanguages: 'languages',
	addLanguage: 'language',
	saveLanguages: 'languages',
	listAgitations: 'agitations',
	addAgitation: 'agitation',
	saveAgitations: 'agitations',
	saveAttributes: 'attributes',
	saveConfiguration: 'attributes',
	suggestAbbreviations: 'abbreviations',
	readDraft: 'draft',
	saveDraft: 'draft',
	deleteDraft: 'workerId',
	listViews: 'views',
	createView: 'view',
	changeView: 'view',
	deleteView: 'viewId',
	countWorkers: 'counts',
	createWorksite: 'worksite',
	chooseWorksite: 'worksite',
	changeWorksite: 'worksite',
	deleteWorksite: 'worksite',
	readSettings: 'settings',
	saveSettings: 'settings',
	resetSettings: 'settings'
};

/** The actions that change nothing. */
const reads: ReadonlySet<CallName> = new Set<CallName>([
	'loadDataset',
	'countWorkers',
	'readRuntime',
	'listLanguages',
	'listAgitations',
	'readDraft',
	'listViews',
	'previewConfiguration',
	'suggestAbbreviations',
	'previewMerge',
	'readSettings',
	'readAutoBackup',
	'readDataFile',
	'readLogs',
	'bootStatus',
	'syncAccount',
	'syncStatus',
	'readLogs'
]);

/** Whether this action changes nothing. */
export const isRead = (name: CallName): boolean => reads.has(name);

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

/** The body of a request for this action. */
function bodyOf(name: CallName, input: unknown, id?: string): unknown {
	switch (name) {
		case 'importWorkers':
			return { action: name, input: Array.isArray(input) ? { contacts: input } : (input ?? {}) };
		case 'editWorker':
			return { action: name, input: { id, change: toWorkerChange(input) } };
		case 'changeWorkers':
			return { action: name, input: toChangeWorkers(input) };
	}
	if (!isMoved(name)) return input;
	if (id !== undefined) return { action: name, input: { id, ...(input as object | undefined) } };
	const key = moved[name];
	return { action: name, input: key && Array.isArray(input) ? { [key]: input } : (input ?? null) };
}

/** The status the old address answered a failure with, which the tests still read. */
function failureStatus(code: string | undefined): number {
	if (code?.startsWith('sync_') || code?.startsWith('email_')) return 409;
	switch (code) {
		case 'boot_wrong_key':
			return 401;
		case 'boot_state_conflict':
		case 'no_active_worksite':
		case 'stale_configuration_preview':
		case 'configuration_resolution_required':
		case 'merge_drafts_unresolved':
		case 'merge_stale':
		case 'undo_expired':
		case 'import_stale_vocabulary':
		case 'view_name_taken':
			return 409;
		case 'worker_not_found':
		case 'view_not_found':
		case 'worksite_not_found':
			return 404;
		case 'database_locked':
			return 423;
		case 'database':
		case 'stored_data_invalid':
		case 'unexpected':
			return 500;
		default:
			return 400;
	}
}

/** A moved action's answer as the tests read it: a status, and the value under its key (or directly). */
function answerOf(
	name: CallName,
	status: number,
	body: unknown
): { status: number; body: unknown } {
	const reply = body as { value?: unknown; code?: string; message?: string };
	if (!isMoved(name) || status !== 200) return { status, body };
	if ('value' in reply) {
		if (name === 'changeWorkers') return { status, body: {} };
		const key = moved[name];
		return {
			status: name === 'createWorker' || name === 'createView' ? 201 : 200,
			body: key ? { [key]: reply.value } : reply.value
		};
	}
	return {
		status: failureStatus(reply.code),
		body: { message: reply.message }
	};
}

/** `id` is the record the action is about; `query` is what follows the address's `?`. */
export type CallOptions = { id?: string; query?: string; headers?: Record<string, string> };

/** Where one action is sent. */
export function addressOf(
	name: CallName,
	{ query }: CallOptions = {}
): { method: string; path: string } {
	const [method, path] = calls[name].split(' ') as [string, string];
	return { method, path: query ? `${path}?${query}` : path };
}

/** The part of a URL that says these actions, whatever the method. */
function pattern(names: readonly CallName[]): RegExp {
	const paths = names.map((name) => addressOf(name).path);
	return new RegExp(`^[a-z]+://[^/]+(?:${[...new Set(paths)].join('|')})(?:[?#].*)?$`);
}

type Sent = { method(): string; url(): string; postData(): string | null };

/** Whether a request of the page's is this action, for one id if given. */
export function isCall(request: Sent, name: CallName, id?: string): boolean {
	if (!calls[name].startsWith(`${request.method()} `)) return false;
	if (!pattern([name]).test(request.url())) return false;
	if (!isMoved(name)) return true;
	const sent = JSON.parse(request.postData() ?? '{}') as {
		action?: string;
		input?: { id?: string } | null;
	};
	return sent.action === name && (id === undefined || sent.input?.id === id);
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
		data: bodyOf(name, input, options.id),
		headers: options.headers
	});
	if (!isMoved(name)) return response;
	const { status, body } = answerOf(name, response.status(), await response.json());
	return Object.assign(Object.create(response), {
		status: () => status,
		ok: () => status < 300,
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
	const sent = bodyOf(name, input, options.id);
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
	return target.route(pattern(list), async (route) => {
		if (list.some((name) => isCall(route.request(), name, id))) await handler(route);
		else await route.fallback();
	});
}

/** Removes what `onCall` set for the same actions. */
export function offCall(
	target: Page | BrowserContext,
	names: CallName | CallName[]
): Promise<void> {
	return target.unroute(pattern([names].flat()));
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
		if (isMoved(name)) {
			return route.fulfill({
				status: 200,
				json: { code: code ?? 'unexpected', message: message ?? 'Injected failure' }
			});
		}
		return route.fulfill({ status, json: { message, code } });
	});
}
