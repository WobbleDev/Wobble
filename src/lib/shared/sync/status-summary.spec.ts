import { describe, expect, it } from 'vitest';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import type { WorksiteSyncSummary } from '#lib/client/generated/WorksiteSyncSummary.ts';
import {
	activeSyncReadout,
	navSyncLabel,
	peerActivityLabel,
	peerDeliveryLabel,
	peerMembershipLabel,
	peerVerificationLabel,
	pendingRequestCount,
	switcherSyncSubtitle,
	syncDotClass,
	syncDotTone
} from './status-summary.ts';

const base: SyncStatus = {
	worksiteId: 'one',
	mode: 'always_available_dropbox',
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

describe('sync status summary', () => {
	it('derives dot tones and CSS classes for local, active, warning and error states', () => {
		expect(syncDotTone(undefined)).toBe('neutral');
		expect(syncDotTone({ ...base, mode: 'off' })).toBe('neutral');
		expect(syncDotTone(base)).toBe('neutral');
		expect(syncDotTone({ ...base, retrying: true })).toBe('warning');
		expect(syncDotTone({ ...base, lifecycleState: 'needs_relink' })).toBe('warning');
		expect(syncDotTone({ ...base, lifecycleState: 'peer_conflict_halted' })).toBe('error');
		expect(syncDotTone({ ...base, lifecycleState: 'revoked' })).toBe('error');
		expect(syncDotClass('success')).toBe('bg-state-success');
		expect(syncDotClass('warning')).toBe('bg-[var(--state-warning)]');
		expect(syncDotClass('error')).toBe('bg-state-error');
		expect(syncDotClass('neutral')).toBe('bg-ink-3');
	});
	it('labels the navigation rail statuses', () => {
		expect(navSyncLabel({ ...base, mode: 'off' })).toBe('Local only');
		expect(navSyncLabel(base)).toBe('Waiting for teammates');
		expect(navSyncLabel({ ...base, pending: true })).toBe('Saved locally');
		expect(navSyncLabel({ ...base, retrying: true })).toBe('Offline · Retrying');
		expect(navSyncLabel({ ...base, lifecycleState: 'needs_relink' })).toBe('Needs attention');
		expect(navSyncLabel({ ...base, lifecycleState: 'peer_conflict_halted' })).toBe(
			'Sync paused — conflict'
		);
		expect(navSyncLabel({ ...base, lifecycleState: 'revoked' })).toBe('Device removed');
	});
	it('counts pending requests and labels the rail with them', () => {
		const status: SyncStatus = {
			...base,
			invites: [
				{
					inviteId: 'a',
					target: null,
					requester: 'dev-b',
					requesterName: 'Sam',
					safetyNumber: '111 222',
					ticket: null,
					expiresAt: 10
				}
			]
		};
		expect(pendingRequestCount(status)).toBe(1);
		expect(navSyncLabel(status)).toBe('1 join request');
	});
	it('labels switcher subtitles for each mode and lifecycle', () => {
		const summary = (over: Partial<WorksiteSyncSummary>): WorksiteSyncSummary => ({
			worksiteId: 'one',
			mode: 'always_available_dropbox',
			lifecycleState: 'active',
			activeCount: 2,
			pendingRequests: 0,
			...over
		});
		expect(switcherSyncSubtitle(undefined)).toBe('Local only');
		expect(switcherSyncSubtitle(summary({}))).toBe('Always-Available · 2 devices');
		expect(switcherSyncSubtitle(summary({ mode: 'direct_arti' }))).toBe('Direct Sync · 2 devices');
		expect(switcherSyncSubtitle(summary({ lifecycleState: 'disconnected_after_restore' }))).toBe(
			'Restored · disconnected'
		);
		expect(switcherSyncSubtitle(summary({ lifecycleState: 'peer_conflict_halted' }))).toBe(
			'Sync paused — conflict'
		);
	});
	it('formats peer activity and active readouts', () => {
		const now = 1_700_000_060_000;
		expect(peerActivityLabel({ ...base.peers[0], reachable: true }, now)).toBe('Reachable');
		expect(peerActivityLabel({ ...base.peers[0], lastSeenAt: 1_700_000_000 }, now)).toContain(
			'Last seen'
		);
		expect(peerActivityLabel({ ...base.peers[0], lastSeenAt: null, reachable: false }, now)).toBe(
			'No activity yet'
		);
		expect(activeSyncReadout({ ...base, lastSyncedAt: 1_700_000_000 }, now)).toBe(
			'Waiting for teammates'
		);
		expect(
			activeSyncReadout(
				{
					...base,
					mode: 'direct_arti',
					peers: [
						base.peers[0],
						{
							deviceId: 'dev-b',
							deviceName: 'Sam',
							thisComputer: false,
							lastSeenAt: null,
							reachable: true
						}
					]
				},
				now
			)
		).toBe('1 peer reachable');
	});
	it('never reads as synced while a newer Wobble’s changes are held', () => {
		// Retrying as well: a device that can keep no more of them retries until it is updated.
		const held = { ...base, mode: 'direct_arti' as const, needsUpdate: true, retrying: true };
		expect(navSyncLabel(held)).toBe('Action needed');
		expect(activeSyncReadout(held)).toBe('Action needed');
		expect(syncDotTone({ ...base, needsUpdate: true })).toBe('warning');
	});
	it('labels membership, verification, and confirmed-only delivery', () => {
		expect(peerMembershipLabel('member')).toBe('Member');
		expect(peerMembershipLabel('pending')).toBe('Awaiting approval');
		expect(peerMembershipLabel('removed')).toBe('Removed');
		expect(peerVerificationLabel({ thisComputer: true })).toBe('This computer');
		expect(peerVerificationLabel({ thisComputer: false, safetyNumber: '123 456' })).toBe(
			'Compare safety number'
		);
		expect(peerVerificationLabel({ thisComputer: false, safetyNumber: null })).toBe(
			'No verification yet'
		);
		const peer = {
			deviceId: 'dev-b',
			deviceName: 'Sam',
			thisComputer: false,
			lastSeenAt: 1_700_000_000,
			reachable: false
		};
		expect(peerDeliveryLabel(base.peers[0], ['dev-a'])).toBe('This computer');
		expect(peerDeliveryLabel(peer, ['dev-b'])).toBe('Synced');
		expect(peerDeliveryLabel(peer, [])).toBe('Unconfirmed');
	});
});
