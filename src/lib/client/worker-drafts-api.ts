import type { PendingNoteDraft } from '#lib/client/generated/PendingNoteDraft.ts';
import type { WorkerDraft } from '#lib/client/generated/WorkerDraft.ts';
import type { WorkerDraftInput } from '#lib/client/generated/WorkerDraftInput.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { core } from './generated/core.ts';

export type { PendingNoteDraft, WorkerDraft, WorkerDraftInput };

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

/** Sends the newest write again, once an older one that may have landed over it is answered. */
const resend = (key: string) => () => void enqueue(key, { ...newest.get(key)! }).catch(() => {});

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
		// The core may still handle an overtaken write, over the newer one.
		if (!answered) void flight?.then(resend(key), resend(key));
	} while (queue.latest !== queue.sent);
	queues.delete(key);
	if (failure) throw failure.error;
}

/** Resolves or rejects with the write that ends up stored, which may be a newer one. */
function writeDraft(
	workerId: string,
	draft: WorkerDraftInput | null,
	send: (worksiteId: string | null) => Promise<void>
): Promise<void> {
	// Read now: a write that waits still belongs to the Worksite it was made in.
	const worksiteId = readStoredActiveWorksiteId();
	const write: Write = {
		draft: draft && { ...draft, updatedAt: new Date().toISOString() },
		send: () => send(worksiteId)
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
	for (const [key, { latest, sent }] of queues) {
		if (latest === sent) continue;
		const copy = latest.send();
		hurried.push(copy);
		// Should the page live, the core may handle this copy after newer typing.
		const settled = () => {
			if (newest.get(key) !== latest) resend(key)();
		};
		void copy.then(settled, settled);
	}
	return Promise.allSettled(hurried);
}

/** Each stores typing that no draft write holds yet. */
const typing = new Set<() => void>();

/** Runs `store` whenever open typing has to be stored now. Returns its removal. */
export function beforeSettling(store: () => void): () => void {
	typing.add(store);
	return () => typing.delete(store);
}

/** Sends open typing to the core now, without waiting for it. */
export function storeTyping(): void {
	for (const store of typing) store();
}

/**
 * Stores open typing, then waits for the draft writes on the way, but never long enough to
 * trap a quit. Past the limit, what still waits is sent rather than dropped.
 */
export async function settleDraftWrites(limitMs = 2000): Promise<void> {
	storeTyping();
	const within = (work: Promise<unknown>, ms: number) =>
		Promise.race([work, new Promise((resolve) => setTimeout(resolve, ms))]);
	await within(Promise.allSettled([...queues.values()].map((queue) => queue.done)), limitMs);
	// A moment for the core to take them before the app exits.
	await within(hurryDraftWrites(), 500);
}

const store = (workerId: string, draft: WorkerDraftInput, worksite: string | null) =>
	core.saveDraft(
		{
			id: workerId,
			update: draft.update,
			pendingNote: draft.pendingNote,
			base: draft.base
		},
		{ worksite }
	);

/** Writes (or replaces) one Worker's draft. */
export function saveWorkerDraft(workerId: string, draft: WorkerDraftInput): Promise<void> {
	return writeDraft(workerId, draft, async (worksite) => {
		await store(workerId, draft, worksite);
	});
}

/** Writes one Worker's draft when none is stored. A draft already there stays as it is. */
export function addWorkerDraft(workerId: string, draft: WorkerDraftInput): Promise<void> {
	return writeDraft(workerId, draft, async (worksite) => {
		if (await core.readDraft({ id: workerId }, { worksite })) return;
		await store(workerId, draft, worksite);
	});
}

/** Forgets one Worker's draft. */
export function deleteWorkerDraft(workerId: string): Promise<void> {
	return writeDraft(workerId, null, async (worksite) => {
		await core.deleteDraft({ id: workerId }, { worksite });
	});
}
