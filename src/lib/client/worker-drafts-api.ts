import type { DraftReply } from '#lib/client/generated/DraftReply.ts';
import type { PendingNoteDraft } from '#lib/client/generated/PendingNoteDraft.ts';
import type { WorkerDraft } from '#lib/client/generated/WorkerDraft.ts';
import type { WorkerDraftInput } from '#lib/client/generated/WorkerDraftInput.ts';
import { isRecord } from './api-decode.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { activeWorksiteHeaderName, jsonInit, requestJson, requestVoid } from './request-json.ts';

export type { PendingNoteDraft, WorkerDraft, WorkerDraftInput };

export function decodeDraft(value: unknown): WorkerDraft | null {
	const draft = value as DraftReply['draft'] | undefined;
	if (draft === null || draft === undefined) return null;
	return {
		update: draft.update,
		pendingNote: { text: draft.pendingNote.text },
		base: draft.base === null ? null : draft.base,
		updatedAt: draft.updatedAt
	};
}

/** The stored draft for one Worker (or the sentinel "new"), or null. */
export function getWorkerDraft(workerId: string): Promise<WorkerDraft | null> {
	return requestJson(
		`/api/worker-drafts/${encodeURIComponent(workerId)}`,
		{ method: 'GET' },
		(status) => `Could not load the draft (HTTP ${status}).`,
		(value) => decodeDraft(isRecord(value) ? value.draft : undefined)
	);
}

/*
 * Draft writes go one at a time per Worker. Each replaces the whole stored draft and the
 * core promises no order between two requests, so an older save handled last would
 * overwrite newer typing. Only the newest write waits behind the one in flight.
 */
type Write = {
	/** What this write leaves stored; null for a delete. */
	draft: WorkerDraft | null;
	send: () => Promise<void>;
};
type Queue = {
	latest: Write;
	sent: Write;
	done: Promise<void>;
	/** Stops waiting for the write in flight. */
	overtake: () => void;
	stall?: ReturnType<typeof setTimeout>;
};
/** How long a newer write waits for one that may never be answered, before it goes anyway. */
const STALLED_WRITE_MS = 10_000;
const queues = new Map<string, Queue>();
/** The newest write made for each Worker, to send again if an overtaken one turns up late. */
const newest = new Map<string, Write>();

/** Sends the newest write until none is waiting, and ends as the last one did. */
async function drain(key: string, queue: Queue): Promise<void> {
	let failure: { error: unknown } | null;
	do {
		queue.sent = queue.latest;
		failure = null;
		const overtaken = new Promise<void>((resolve) => (queue.overtake = resolve));
		const sent = queue.sent;
		let answered = false;
		let flight: Promise<void> | undefined;
		try {
			flight = sent.send().finally(() => (answered = true));
			await Promise.race([flight, overtaken]);
		} catch (error) {
			failure = { error };
		}
		clearTimeout(queue.stall);
		queue.stall = undefined;
		// The core may still handle an overtaken write, over the newer one. Once it is
		// answered, the newest goes again.
		if (!answered) {
			const resend = () => void enqueue(key, { ...newest.get(key)! }).catch(() => {});
			void flight?.then(resend, resend);
		}
	} while (queue.latest !== queue.sent);
	queues.delete(key);
	if (failure) throw failure.error;
}

/** Resolves or rejects with the write that ends up stored, which may be a newer one. */
function writeDraft(
	workerId: string,
	draft: WorkerDraftInput | null,
	init: RequestInit,
	fallbackMessage: (status: number) => string
): Promise<void> {
	// Read now: a write that waits still belongs to the Worksite it was made in.
	const worksiteId = readStoredActiveWorksiteId();
	const headers = new Headers(init.headers);
	if (worksiteId !== null) headers.set(activeWorksiteHeaderName, worksiteId);
	const path = `/api/worker-drafts/${encodeURIComponent(workerId)}`;
	const write: Write = {
		draft: draft && { ...draft, updatedAt: new Date().toISOString() },
		send: () => requestVoid(path, { ...init, headers }, fallbackMessage)
	};

	return enqueue(`${worksiteId}/${workerId}`, write);
}

function enqueue(key: string, write: Write): Promise<void> {
	newest.set(key, write);
	const running = queues.get(key);
	if (running) {
		running.latest = write;
		running.stall ??= setTimeout(() => running.overtake(), STALLED_WRITE_MS);
		return running.done;
	}
	const queue: Queue = { latest: write, sent: write, done: Promise.resolve(), overtake: () => {} };
	queues.set(key, queue);
	queue.done = drain(key, queue);
	return queue.done;
}

/**
 * What the newest write still on the way leaves stored (null: a delete), or undefined when
 * none is, and the core's answer is current.
 */
export function pendingDraftWrite(workerId: string): WorkerDraft | null | undefined {
	return queues.get(`${readStoredActiveWorksiteId()}/${workerId}`)?.latest.draft;
}

/**
 * The page is being hidden or unloaded and may not live to take its turn: send what waits
 * now. It stays queued and is sent again in order, should the page live.
 */
export function hurryDraftWrites(): Promise<unknown> {
	const hurried: Promise<void>[] = [];
	for (const { latest, sent } of queues.values()) {
		if (latest !== sent) hurried.push(latest.send());
	}
	return Promise.allSettled(hurried);
}

/**
 * Waits for the draft writes on the way, but never long enough to trap a quit. Past the
 * limit, what still waits is sent rather than dropped.
 */
export async function settleDraftWrites(limitMs = 2000): Promise<void> {
	const within = (work: Promise<unknown>, ms: number) =>
		Promise.race([work, new Promise((resolve) => setTimeout(resolve, ms))]);
	await within(Promise.allSettled([...queues.values()].map((queue) => queue.done)), limitMs);
	// A moment for the core to take them before the app exits.
	await within(hurryDraftWrites(), 500);
}

/** Writes (or replaces) one Worker's draft. */
export function saveWorkerDraft(workerId: string, draft: WorkerDraftInput): Promise<void> {
	return writeDraft(
		workerId,
		draft,
		jsonInit('PUT', draft),
		(status) => `Could not save the draft (HTTP ${status}).`
	);
}

/** Forgets one Worker's draft. */
export function deleteWorkerDraft(workerId: string): Promise<void> {
	return writeDraft(
		workerId,
		null,
		{ method: 'DELETE' },
		(status) => `Could not discard the draft (HTTP ${status}).`
	);
}
