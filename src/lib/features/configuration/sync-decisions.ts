import type { SyncInvitation } from '#lib/client/generated/SyncInvitation.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';

export type SyncDecisionKind =
	| 'blocker_conflict'
	| 'blocker_revoked'
	| 'blocker_restore'
	| 'blocker_relink'
	| 'blocker_setup'
	| 'evidence'
	| 'approval_request';

export type SyncDecision = {
	id: string;
	kind: SyncDecisionKind;
	title: string;
	actionable: boolean;
	reason?: string;
	invite?: SyncInvitation;
};

function lifecycleBlocker(status: SyncStatus): SyncDecision | null {
	switch (status.lifecycleState) {
		case 'peer_conflict_halted':
			return {
				id: 'blocker:conflict',
				kind: 'blocker_conflict',
				title: m.sync_conflict_paused(),
				actionable: true,
				reason: m.sync_conflict()
			};
		case 'revoked':
			return {
				id: 'blocker:revoked',
				kind: 'blocker_revoked',
				title: m.sync_device_removed(),
				actionable: true,
				reason: m.sync_revoked()
			};
		case 'disconnected_after_restore':
			return {
				id: 'blocker:restore',
				kind: 'blocker_restore',
				title: m.sync_subtitle_restored(),
				actionable: true,
				reason: m.sync_restored()
			};
		case 'needs_relink':
			return {
				id: 'blocker:relink',
				kind: 'blocker_relink',
				title: m.sync_needs_attention(),
				actionable: true,
				reason: m.sync_relink()
			};
		case 'active':
			if (status.needsSetup) {
				return {
					id: 'blocker:setup',
					kind: 'blocker_setup',
					title: m.sync_action_needed(),
					actionable: true,
					reason: m.sync_setup()
				};
			}
			return null;
	}
}

export function needsMembershipEvidence(status: SyncStatus | undefined): boolean {
	if (!status) return false;
	return (
		status.mode === 'direct_arti' &&
		status.revokedPeers.length > 0 &&
		(status.lifecycleState === 'active' || status.lifecycleState === 'peer_conflict_halted')
	);
}

/**
 * Returns one ordered list of actionable and blocked Sync decisions:
 * 1. Active lifecycle blocker (conflict, revoked, restore, relink, setup)
 * 2. Pending membership evidence (Direct Sync with revoked peers)
 * 3. Approval requests in their existing order (read-only when blocked)
 */
export function deriveSyncDecisions(status: SyncStatus | undefined): SyncDecision[] {
	if (!status || status.mode === 'off') return [];
	const decisions: SyncDecision[] = [];
	const blocker = lifecycleBlocker(status);
	if (blocker) {
		decisions.push(blocker);
	}
	if (needsMembershipEvidence(status)) {
		decisions.push({
			id: 'evidence:group-proof',
			kind: 'evidence',
			title: m.sync_proof(),
			actionable: true
		});
	}
	const requestsActionable = blocker === null;
	const requestInvites = status.invites.filter((invite) => invite.requester !== null);
	for (const invite of requestInvites) {
		decisions.push({
			id: `request:${invite.inviteId}`,
			kind: 'approval_request',
			title: invite.requesterName ?? invite.requester ?? m.sync_requester_fallback(),
			actionable: requestsActionable,
			reason: requestsActionable ? undefined : blocker.reason,
			invite
		});
	}
	return decisions;
}

/**
 * Top decision title and total outstanding decision count for a collapsed heading.
 */
export function syncCollapsedHeadingSummary(
	status: SyncStatus | undefined
): { title: string; count: number } | null {
	const decisions = deriveSyncDecisions(status);
	if (decisions.length === 0) return null;
	return { title: decisions[0].title, count: decisions.length };
}
