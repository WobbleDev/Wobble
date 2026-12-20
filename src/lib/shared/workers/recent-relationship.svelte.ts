/**
 * Session-scoped transient cue host for recently added local Relationships.
 *
 * Stores only `(worksiteId, sorted pair)` deduplicated per pair, using a
 * monotonic timestamp checked on access (5 minute TTL). Never persists.
 */
import { SvelteMap } from 'svelte/reactivity';

export const RECENT_RELATIONSHIP_TTL_MS = 5 * 60 * 1000;

export function canonicalPairKey(a: string, b: string): string {
	return a <= b ? `${a}\u0000${b}` : `${b}\u0000${a}`;
}

type PendingCue = {
	worksiteId: string;
	pairKey: string;
	a: string;
	b: string;
	createdAt: number;
};

export function createRecentRelationshipHost(options: { now?: () => number } = {}) {
	const now =
		options.now ?? (() => (typeof performance !== 'undefined' ? performance.now() : Date.now()));
	const pending = new SvelteMap<string, PendingCue>();

	function entryKey(worksiteId: string, pairKey: string): string {
		return `${worksiteId}\u0001${pairKey}`;
	}

	function pruneExpired(timestamp: number) {
		for (const [key, entry] of pending) {
			if (timestamp - entry.createdAt >= RECENT_RELATIONSHIP_TTL_MS) {
				pending.delete(key);
			}
		}
	}

	function publish(worksiteId: string, idA: string, idB: string) {
		if (!worksiteId || !idA || !idB || idA === idB) return;
		const timestamp = now();
		pruneExpired(timestamp);
		const [a, b] = idA <= idB ? [idA, idB] : [idB, idA];
		const pairKey = canonicalPairKey(a, b);
		const key = entryKey(worksiteId, pairKey);
		pending.set(key, { worksiteId, pairKey, a, b, createdAt: timestamp });
	}

	function discardPair(worksiteId: string, idA: string, idB: string) {
		if (!worksiteId || !idA || !idB) return;
		pending.delete(entryKey(worksiteId, canonicalPairKey(idA, idB)));
	}

	function clear() {
		pending.clear();
	}

	function clearWorksite(worksiteId: string) {
		for (const [key, entry] of pending) {
			if (entry.worksiteId === worksiteId) pending.delete(key);
		}
	}

	/**
	 * Consumes any non-expired pending cues for `worksiteId` whose canonical pair
	 * key is present in `visibleEdgeKeys`. Pairs currently hidden stay queued.
	 */
	function consumeVisible(worksiteId: string, visibleEdgeKeys: ReadonlySet<string>): string[] {
		const timestamp = now();
		pruneExpired(timestamp);
		if (!worksiteId || pending.size === 0) return [];
		const consumed: string[] = [];
		for (const [key, entry] of pending) {
			if (entry.worksiteId !== worksiteId) continue;
			if (!visibleEdgeKeys.has(entry.pairKey)) continue;
			consumed.push(entry.pairKey);
			pending.delete(key);
		}
		return consumed;
	}

	return {
		get size() {
			return pending.size;
		},
		publish,
		discardPair,
		clear,
		clearWorksite,
		consumeVisible
	};
}

export const recentRelationship = createRecentRelationshipHost();
export type RecentRelationshipHost = ReturnType<typeof createRecentRelationshipHost>;
