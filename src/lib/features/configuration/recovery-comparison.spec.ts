import { describe, expect, it } from 'vitest';
import type { SyncConflictBranch } from '#lib/client/generated/SyncConflictBranch.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import {
	buildRecoveryComparison,
	createAdoptionSnapshot,
	isAdoptionSnapshotFresh
} from './recovery-comparison.ts';

const branchA: SyncConflictBranch = {
	canAdopt: true,
	branchId: 'branch-a',
	safetyNumber: '123 456',
	signerDeviceId: 'dev-a',
	signerDeviceName: 'Kitchen laptop',
	revokedDeviceIds: ['dev-x', 'dev-y'],
	revokedDeviceNames: ['Old laptop', 'Tablet']
};

const base: SyncStatus = {
	worksiteId: 'ws-1',
	mode: 'direct_arti',
	lifecycleState: 'peer_conflict_halted',
	epoch: 2,
	lastSyncedAt: null,
	deviceId: 'dev-a',
	deviceName: 'Kitchen laptop',
	peers: [],
	revokedPeers: [],
	invites: [],
	conflictBranches: [branchA],
	pending: false,
	retrying: false,
	confirmed: [],
	queued: 3,
	missingHistory: false,
	confirmedAt: null,
	uploadedAt: null,
	review: 'rev-token-1',
	needsSetup: false,
	needsUpdate: false
};

describe('recovery comparison', () => {
	it('invalidates adoption snapshot when review, queued count, branch, or removal set changes', () => {
		const snapshot = createAdoptionSnapshot(base, branchA);
		expect(snapshot).not.toBeNull();
		expect(isAdoptionSnapshotFresh(snapshot!, base)).toBe(true);
		expect(isAdoptionSnapshotFresh(snapshot!, { ...base, review: 'rev-token-2' })).toBe(false);
		expect(isAdoptionSnapshotFresh(snapshot!, { ...base, queued: 4 })).toBe(false);
		expect(isAdoptionSnapshotFresh(snapshot!, { ...base, worksiteId: 'ws-2' })).toBe(false);
		expect(
			isAdoptionSnapshotFresh(snapshot!, {
				...base,
				conflictBranches: [{ ...branchA, revokedDeviceIds: ['dev-x'] }]
			})
		).toBe(false);
		expect(
			isAdoptionSnapshotFresh(snapshot!, {
				...base,
				conflictBranches: [{ ...branchA, canAdopt: false }]
			})
		).toBe(false);
	});

	it('builds three columns and shows Unavailable instead of inventing zero or leaking tokens', () => {
		const model = buildRecoveryComparison({
			worksiteName: 'North Plant',
			status: base,
			branch: branchA
		});
		expect(model.local.heading).toBe('On this computer');
		expect(model.local.body).toBe('North Plant');
		expect(model.proposed.heading).toBe('Proposed change');
		expect(model.proposed.body).toContain('Kitchen laptop');
		expect(model.proposed.body).toContain('Old laptop, Tablet');
		expect(model.proposed.body).not.toContain('rev-token-1');
		expect(model.waiting.heading).toBe('Waiting to send');
		expect(model.waiting.body).toContain('3');

		const unknown = buildRecoveryComparison({
			worksiteName: undefined,
			status: undefined
		});
		expect(unknown.local.body).toBe('Unavailable');
		expect(unknown.proposed.body).toBe('Unavailable');
		expect(unknown.waiting.body).toBe('Unavailable');
	});
});
