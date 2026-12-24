import { describe, expect, it } from 'vitest';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { deriveSyncDecisions, syncCollapsedHeadingSummary } from './sync-decisions.ts';

const base: SyncStatus = {
	worksiteId: 'one',
	mode: 'direct_arti',
	lifecycleState: 'active',
	epoch: 1,
	lastSyncedAt: 1_700_000_000,
	deviceId: 'dev-a',
	deviceName: 'Kitchen laptop',
	peers: [
		{
			deviceId: 'dev-a',
			deviceName: 'Kitchen laptop',
			thisComputer: true,
			lastSeenAt: null,
			reachable: false
		}
	],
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
};

describe('sync decisions', () => {
	it('orders lifecycle blocker before evidence and approval requests, blocking approvals', () => {
		const status: SyncStatus = {
			...base,
			lifecycleState: 'peer_conflict_halted',
			revokedPeers: [{ deviceId: 'dev-r', deviceName: 'Old phone' }],
			invites: [
				{
					inviteId: 'inv-1',
					target: null,
					requester: 'dev-b',
					requesterName: 'Sam',
					safetyNumber: '111 222',
					ticket: null,
					expiresAt: 100
				},
				{
					inviteId: 'inv-2',
					target: null,
					requester: 'dev-c',
					requesterName: 'Alex',
					safetyNumber: '333 444',
					ticket: null,
					expiresAt: 200
				}
			]
		};
		const decisions = deriveSyncDecisions(status);
		expect(decisions.map((d) => d.kind)).toEqual([
			'blocker_conflict',
			'evidence',
			'approval_request',
			'approval_request'
		]);
		expect(decisions[0].actionable).toBe(true);
		expect(decisions[2].actionable).toBe(false);
		expect(decisions[2].title).toBe('Sam');
		expect(decisions[3].title).toBe('Alex');
		expect(decisions[2].reason).toBeTruthy();

		const summary = syncCollapsedHeadingSummary(status);
		expect(summary).toEqual({ title: 'Sync paused — conflict', count: 4 });
	});

	it('marks approval requests actionable when there is no blocker', () => {
		const status: SyncStatus = {
			...base,
			invites: [
				{
					inviteId: 'inv-1',
					target: null,
					requester: 'dev-b',
					requesterName: 'Sam',
					safetyNumber: '111 222',
					ticket: null,
					expiresAt: 100
				}
			]
		};
		const decisions = deriveSyncDecisions(status);
		expect(decisions).toHaveLength(1);
		expect(decisions[0].actionable).toBe(true);
		expect(decisions[0].reason).toBeUndefined();
	});

	it('returns empty for local-only mode', () => {
		expect(deriveSyncDecisions({ ...base, mode: 'off' })).toEqual([]);
		expect(syncCollapsedHeadingSummary(undefined)).toBeNull();
	});
});
