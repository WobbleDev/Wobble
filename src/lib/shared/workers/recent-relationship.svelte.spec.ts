// @module-tag mapping
import { describe, expect, it } from 'vitest';
import {
	RECENT_RELATIONSHIP_TTL_MS,
	canonicalPairKey,
	createRecentRelationshipHost
} from './recent-relationship.svelte.ts';

describe('recentRelationship host', () => {
	it('deduplicates reversed endpoints and consumes once when visible', () => {
		const clock = 1000;
		const host = createRecentRelationshipHost({ now: () => clock });
		host.publish('ws-1', 'b', 'a');
		host.publish('ws-1', 'a', 'b');
		expect(host.size).toBe(1);

		const pair = canonicalPairKey('a', 'b');
		// Hidden edge stays queued.
		expect(host.consumeVisible('ws-1', new Set([canonicalPairKey('c', 'd')]))).toEqual([]);
		expect(host.size).toBe(1);

		// Different worksite does not consume.
		expect(host.consumeVisible('ws-2', new Set([pair]))).toEqual([]);
		expect(host.size).toBe(1);

		// Matching visible edge consumes once.
		expect(host.consumeVisible('ws-1', new Set([pair]))).toEqual([pair]);
		expect(host.size).toBe(0);
		expect(host.consumeVisible('ws-1', new Set([pair]))).toEqual([]);
	});

	it('discards on removal and expires after 5 minutes', () => {
		let clock = 0;
		const host = createRecentRelationshipHost({ now: () => clock });
		host.publish('ws-1', 'a', 'b');
		host.discardPair('ws-1', 'b', 'a');
		expect(host.size).toBe(0);

		host.publish('ws-1', 'c', 'd');
		clock = RECENT_RELATIONSHIP_TTL_MS;
		expect(host.consumeVisible('ws-1', new Set([canonicalPairKey('c', 'd')]))).toEqual([]);
		expect(host.size).toBe(0);
	});
});
