import { expect, type APIRequestContext, type BrowserContext, type Page } from '@playwright/test';
import type { DatasetReply } from '../src/lib/client/generated/DatasetReply.ts';
import { wireWorkerAttributes } from './answer-wire.ts';
import { call, isRead, nameOf, onCall, type CallName } from './calls.ts';

/** The request header that names a Worksite for a call that names none, on the dev shim. */
export const activeWorksiteHeaderName = 'x-wobble-worksite';

/** The request header that picks the dev shim's in-memory database (`ui` suite). */
export const shimDatabaseHeaderName = 'x-wobble-shim-database';

/** The webview-storage key the client remembers the Active Worksite under. */
export const activeWorksiteStorageKey = 'wobble.active-worksite-id';

const activeWorksiteSeedKey = 'wobble.active-worksite-seed';
let activeWorksiteSeedGeneration = 0;

type WorksiteReply = { value?: { id: string } | null };

/**
 * Makes every request the context sends name this Worksite, and seeds the app's own memory
 * once per call (so later in-app Worksite switches survive reloads and navigations).
 * `headers` are the ones the context already sends: setting headers replaces them all.
 */
export async function activateWorksite(
	context: BrowserContext,
	id: string | null,
	headers: Record<string, string> = {}
): Promise<void> {
	const generation = ++activeWorksiteSeedGeneration;
	await context.setExtraHTTPHeaders(
		id === null ? headers : { ...headers, [activeWorksiteHeaderName]: id }
	);
	await context.addInitScript(
		([key, value, marker, gen]) => {
			// The preview uses about:blank between scenarios. It has no storage origin.
			if (location.href === 'about:blank') return;
			if (Number(localStorage.getItem(marker) ?? '0') >= gen) return;
			if (value === null) localStorage.removeItem(key);
			else localStorage.setItem(key, value);
			localStorage.setItem(marker, String(gen));
		},
		[activeWorksiteStorageKey, id, activeWorksiteSeedKey, generation] as [
			string,
			string | null,
			string,
			number
		]
	);
}

/**
 * Keeps the context header and seeded storage in step with the Worksite the app itself
 * switches to.
 */
export async function followActiveWorksite(
	context: BrowserContext,
	headers: Record<string, string> = {}
): Promise<void> {
	await onCall(context, 'chooseWorksite', async (route) => {
		try {
			const body = route.request().postDataJSON() as { input?: { id?: unknown } };
			if (typeof body?.input?.id === 'string') {
				await activateWorksite(context, body.input.id, headers);
			}
		} catch {
			// A non-JSON selection body is the handler's refusal to give; leave the header alone.
		}
		await route.continue();
	});

	await onCall(context, ['createWorksite', 'deleteWorksite'], async (route) => {
		const response = await route.fetch();
		const body = (await response.json()) as WorksiteReply;
		await activateWorksite(context, body.value?.id ?? null, headers);
		await route.fulfill({ response });
	});
}

/** Reads the Worksite id the client stored, as the browser sees it. */
export function readStoredActiveWorksiteId(page: Page): Promise<string | null> {
	return page.evaluate((key) => localStorage.getItem(key), activeWorksiteStorageKey);
}

/**
 * The fields a seed may set on a Worker. Attribute values are text: `createWorker`
 * maps them to answer ids itself, so pass the text, not a wire payload.
 */
export type WorkerSeed = {
	name?: string;
	email?: string;
	assessment?: string;
	attributes?: Record<string, string | string[]>;
	agitations?: string[];
	/** Ids of Workers this one is tied to, as `createWorker` returned them. */
	relationships?: string[];
	notes?: { id: string; text: string; timestamp: string }[];
};

/**
 * The writable half of a Worker read back from the dataset: the id names the
 * record, so the Worker PUT rejects it. Spread the result into an update body
 * and override the fields being changed.
 */
export function workerUpdateFrom<T extends { id: string }>(worker: T): Omit<T, 'id'> {
	const body = { ...worker } as Record<string, unknown>;
	delete body.id;
	return body as Omit<T, 'id'>;
}

/**
 * Creates one Worker through the full-record endpoint, with every field defaulted.
 * Attribute text is mapped to answer ids; a blank Category stays blank.
 */
export async function createWorker(
	request: APIRequestContext,
	worker: WorkerSeed = {}
): Promise<string> {
	const created = await call(request, 'createWorker', {
		name: worker.name ?? 'A Worker',
		email: worker.email ?? '',
		phone: '',
		assessment: worker.assessment ?? 'Unassessed',
		attributes: wireWorkerAttributes(worker.attributes ?? {}),
		agitations: worker.agitations ?? [],
		languages: [],
		relationships: worker.relationships ?? [],
		notes: worker.notes ?? []
	});
	expect(created.status(), await created.text()).toBe(201);
	return ((await created.json()) as { worker: { id: string } }).worker.id;
}

/**
 * A Worker to create with attribute ids already resolved: pass the ids a definition
 * request returned, as the Configuration specs do. Unlike `createWorker`, this maps
 * nothing, so it is the right helper once the attributes are ids.
 */
export async function createWorkerWithIds(
	request: APIRequestContext,
	worker: {
		name: string;
		attributes?: Record<string, unknown>;
		email?: string;
		phone?: string;
		assessment?: string;
		agitations?: string[];
		languages?: string[];
		relationships?: string[];
		notes?: { id: string; text: string; timestamp: string }[];
	}
): Promise<string> {
	const response = await call(request, 'createWorker', {
		name: worker.name,
		email: worker.email ?? '',
		phone: worker.phone ?? '',
		assessment: worker.assessment ?? 'Unassessed',
		attributes: worker.attributes ?? {},
		agitations: worker.agitations ?? [],
		languages: worker.languages ?? [],
		relationships: worker.relationships ?? [],
		notes: worker.notes ?? []
	});
	expect(response.status(), await response.text()).toBe(201);
	return ((await response.json()) as { worker: { id: string } }).worker.id;
}

/**
 * Records the writes the page sends, by action name, ignoring reads and the read-only
 * Configuration preview.
 */
export function observeWrites(page: Page): string[] {
	const writes: string[] = [];
	page.on('request', (request) => {
		if (request.method() === 'GET') return;
		const name = nameOf(request);
		if (!isRead(name as CallName)) writes.push(name);
	});
	return writes;
}

/** Saves a Worker draft, and fails unless it was stored. */
export async function saveDraft(
	request: APIRequestContext,
	id: string,
	draft: Record<string, unknown>
): Promise<void> {
	const response = await call(request, 'saveDraft', draft, { id });
	expect(response.status(), await response.text()).toBe(200);
}

/**
 * Reads the dataset without `worksites`, the installation-wide list of every Worksite,
 * so that comparisons stay stable while other tests create and delete their own Worksites.
 */
export async function worksiteDataset<T = Omit<DatasetReply, 'worksites'>>(
	request: APIRequestContext
): Promise<T> {
	const response = await call(request, 'loadDataset');
	expect(response.ok(), await response.text()).toBeTruthy();
	const dataset = (await response.json()) as Partial<DatasetReply>;
	delete dataset.worksites;
	return dataset as T;
}

/** Reads the Worksite dataset as a typed view; see `worksiteDataset`. */
export async function readDataset<T = Omit<DatasetReply, 'worksites'>>(
	request: APIRequestContext
): Promise<T> {
	return worksiteDataset<T>(request);
}
