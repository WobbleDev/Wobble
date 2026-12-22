/**
 * The one owner of the open Worksite's data: it reads full snapshots, decides which one
 * counts, and asks the page loads to show it. Pages keep reading `data`.
 */
import { getContext, setContext } from 'svelte';
import type { WorksiteDataset } from '#lib/shared/app/worksite-dataset.ts';

export type ActiveWorksiteHost = {
	/** The Worksite id every request names, or null when none is remembered. */
	remembered: () => string | null;
	remember: (id: string | null) => void;
	/** Asks the core to accept a switch. Rejects when that Worksite is gone. */
	choose: (id: string) => Promise<void>;
	/** Reads one full snapshot of the named Worksite, with no side effects. */
	read: (id: string | null) => Promise<WorksiteDataset>;
	/** Reruns the page loads, opening `href` in the same step when it is given. */
	show: (href?: string) => Promise<void>;
	/** Whether the pages already show this snapshot. */
	isShown: (snapshot: WorksiteDataset) => boolean;
};

export type ActiveWorksite = ReturnType<typeof createActiveWorksite>;

export function createActiveWorksite(host: ActiveWorksiteHost) {
	let accepted: WorksiteDataset | undefined;
	/** The Worksite a switch is waiting for. It is remembered only once its snapshot arrives. */
	let opening: string | undefined;
	let asked = 0;
	let answered = 0;
	let era = 0;
	/** Reloads this owner started whose layout load has not run yet. */
	const handOffs = new Set<symbol>();
	let reading: { covers: number; done: Promise<void> } | undefined;

	const wanted = () => opening ?? host.remembered();

	async function readOnce(covers: number): Promise<void> {
		const id = wanted();
		const startedIn = era;
		const snapshot = await host.read(id);
		// The Worksite changed, or everything was dropped, while this reply was on its way.
		if (startedIn !== era || wanted() !== id) return;
		accepted = snapshot;
		opening = undefined;
		// Reads fall back to another Worksite when the named one is gone, but writes do not.
		const loaded = snapshot.worksite?.id ?? null;
		if (host.remembered() !== loaded) host.remember(loaded);
		answered = covers;
	}

	/** Reads until a snapshot that was requested at or after `ticket` has been accepted. */
	async function readFor(ticket: number): Promise<void> {
		while (answered < ticket) {
			reading ??= {
				covers: asked,
				done: readOnce(asked).finally(() => (reading = undefined))
			};
			const current = reading;
			try {
				await current.done;
			} catch (error) {
				// A read that began before this request says nothing about it: read again.
				if (ticket <= current.covers) throw error;
			}
		}
	}

	/** Reruns the page loads and hands their one layout load the accepted snapshot. */
	async function reload(href?: string): Promise<void> {
		const handOff = Symbol();
		handOffs.add(handOff);
		try {
			await host.show(href);
		} finally {
			handOffs.delete(handOff);
		}
	}

	async function show(href?: string): Promise<void> {
		await reload(href);
		// A cancelled navigation takes its reload with it.
		if (accepted && !host.isShown(accepted)) await reload();
	}

	async function refresh(options: { goto?: string } = {}): Promise<void> {
		const startedIn = era;
		await readFor(++asked);
		if (startedIn === era) await show(options.goto);
	}

	return {
		/**
		 * Reads the Worksite again and shows it. Resolves when the pages show data at least as
		 * new as this call; rejects, and leaves the pages as they were, when the read fails.
		 */
		refresh,
		/** Switches to another Worksite. Nothing changes unless its data could be read. */
		async open(id: string, options: { goto?: string } = {}): Promise<void> {
			await host.choose(id);
			opening = id;
			try {
				await refresh(options);
			} finally {
				if (opening === id) opening = undefined;
			}
		},
		/** For the root layout load only: the snapshot being shown, or a new one. */
		async load(): Promise<WorksiteDataset> {
			// Any other reload may follow a write or a switch, so it reads again.
			const [handOff] = handOffs;
			if (handOff) handOffs.delete(handOff);
			const current = accepted && (accepted.worksite?.id ?? null) === wanted();
			if (!handOff || !current) await readFor(++asked);
			if (!accepted) throw new Error('The Worksite closed while it was being read.');
			return accepted;
		},
		/**
		 * Shows the current snapshot again if the pages have an older one. SvelteKit loads a
		 * page's data when a navigation starts, so a refresh that lands during it is lost.
		 */
		async afterNavigation(): Promise<void> {
			if (accepted && !host.isShown(accepted)) await show();
		},
		/** Drops the data and every pending reply, when storage is no longer open. */
		reset(): void {
			era += 1;
			answered = asked;
			accepted = undefined;
			opening = undefined;
		}
	};
}

const activeWorksiteKey = Symbol('active-worksite');

export function setActiveWorksiteContext(owner: ActiveWorksite): void {
	setContext(activeWorksiteKey, owner);
}

export function getActiveWorksite(): ActiveWorksite {
	const owner = getContext<ActiveWorksite | undefined>(activeWorksiteKey);
	if (!owner) throw new Error('The Active Worksite is unavailable.');
	return owner;
}
