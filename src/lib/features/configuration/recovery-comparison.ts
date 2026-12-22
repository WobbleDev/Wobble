import type { SyncConflictBranch } from '#lib/client/generated/SyncConflictBranch.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';

export type AdoptionSnapshot = {
	worksiteId: string;
	branchId: string;
	review: string;
	revokedDeviceIds: string[];
	queued: number;
};

export type RecoveryComparisonColumn = {
	heading: string;
	body: string;
	detail?: string;
};

export type RecoveryComparisonModel = {
	local: RecoveryComparisonColumn;
	proposed: RecoveryComparisonColumn;
	waiting: RecoveryComparisonColumn;
};

export function createAdoptionSnapshot(
	status: SyncStatus,
	branch: SyncConflictBranch
): AdoptionSnapshot | null {
	if (!branch.canAdopt || !status.review) return null;
	return {
		worksiteId: status.worksiteId,
		branchId: branch.branchId,
		review: status.review,
		revokedDeviceIds: [...branch.revokedDeviceIds].sort(),
		queued: status.queued
	};
}

export function isAdoptionSnapshotFresh(
	snapshot: AdoptionSnapshot | undefined,
	status: SyncStatus | undefined
): boolean {
	if (!snapshot || !status) return false;
	if (status.lifecycleState !== 'peer_conflict_halted') return false;
	if (status.worksiteId !== snapshot.worksiteId) return false;
	if (!status.review || status.review !== snapshot.review) return false;
	if (status.queued !== snapshot.queued) return false;
	const branch = status.conflictBranches.find((entry) => entry.branchId === snapshot.branchId);
	if (!branch || !branch.canAdopt) return false;
	const nextRevoked = [...branch.revokedDeviceIds].sort();
	if (nextRevoked.length !== snapshot.revokedDeviceIds.length) return false;
	return nextRevoked.every((id, index) => id === snapshot.revokedDeviceIds[index]);
}

export function buildRecoveryComparison(params: {
	worksiteName: string | undefined;
	status: SyncStatus | undefined;
	proposedAction?: string;
	branch?: SyncConflictBranch;
}): RecoveryComparisonModel {
	const { worksiteName, status, proposedAction, branch } = params;
	const localName = worksiteName?.trim() || m.sync_recovery_unavailable();
	const localDetail =
		status?.lifecycleState === 'disconnected_after_restore'
			? m.sync_restored()
			: status?.lifecycleState === 'peer_conflict_halted'
				? m.sync_local_body()
				: m.sync_recovery_unavailable();

	let proposedBody: string;
	let proposedDetail: string | undefined;
	if (branch) {
		proposedBody = m.sync_branch_revoked({
			signer: branch.signerDeviceName || m.sync_recovery_unavailable(),
			revoked:
				branch.revokedDeviceNames.length > 0
					? branch.revokedDeviceNames.join(', ')
					: m.sync_recovery_unavailable()
		});
		proposedDetail = branch.canAdopt ? m.sync_resume_confirm() : m.sync_recovery_unavailable();
	} else if (proposedAction && proposedAction.trim()) {
		proposedBody = proposedAction.trim();
	} else {
		proposedBody = m.sync_recovery_unavailable();
	}

	const waitingBody =
		status && typeof status.queued === 'number' && Number.isFinite(status.queued)
			? m.sync_queue({ count: status.queued })
			: m.sync_recovery_unavailable();

	return {
		local: {
			heading: m.sync_recovery_local(),
			body: localName,
			detail: localDetail
		},
		proposed: {
			heading: m.sync_recovery_proposed(),
			body: proposedBody,
			detail: proposedDetail
		},
		waiting: {
			heading: m.sync_recovery_waiting(),
			body: waitingBody
		}
	};
}
