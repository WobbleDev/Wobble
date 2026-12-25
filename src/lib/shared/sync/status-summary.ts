import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
import type { WorksiteSyncSummary } from '#lib/client/generated/WorksiteSyncSummary.ts';
import { formatRelativeTime } from '#lib/i18n/format.ts';
import { m } from '#lib/paraglide/messages.js';

export type SyncDotTone = 'neutral' | 'success' | 'warning' | 'error';

export function syncDotClass(tone: SyncDotTone): string {
	switch (tone) {
		case 'success':
			return 'bg-state-success';
		case 'warning':
			return 'bg-[var(--state-warning)]';
		case 'error':
			return 'bg-state-error';
		case 'neutral':
			return 'bg-ink-3';
	}
}

export function pendingRequestCount(status: SyncStatus): number {
	return status.invites.filter((invite) => invite.requester !== null).length;
}

export function reachablePeerCount(status: SyncStatus): number {
	return status.peers.filter((peer) => !peer.thisComputer && peer.reachable).length;
}

export function delivery(status: SyncStatus) {
	const peers = status.peers.filter(
		(peer) => !peer.thisComputer && peer.deviceId !== status.deviceId
	);
	return {
		count: peers.filter((peer) => status.confirmed.includes(peer.deviceId)).length,
		total: peers.length
	};
}
function delivered(status: SyncStatus) {
	const { count, total } = delivery(status);
	return (
		total > 0 &&
		count === total &&
		!status.needsSetup &&
		!status.needsUpdate &&
		!status.missingHistory &&
		!status.pending &&
		!status.retrying
	);
}
export function syncDotTone(status: SyncStatus | undefined): SyncDotTone {
	if (!status || status.mode === 'off') return 'neutral';
	switch (status.lifecycleState) {
		case 'needs_relink':
		case 'disconnected_after_restore':
			return 'warning';
		case 'peer_conflict_halted':
		case 'revoked':
			return 'error';
		case 'active':
			if (status.retrying || status.pending || status.needsUpdate) return 'warning';
			if (pendingRequestCount(status) > 0) return 'warning';
			return delivered(status) ? 'success' : 'neutral';
	}
}

export function navSyncLabel(status: SyncStatus | undefined): string {
	if (!status) return m.sync_unknown();
	if (status.mode === 'off') return m.sync_local();
	switch (status.lifecycleState) {
		case 'needs_relink':
		case 'disconnected_after_restore':
			return m.sync_needs_attention();
		case 'peer_conflict_halted':
			return m.sync_conflict_paused();
		case 'revoked':
			return m.sync_device_removed();
		case 'active': {
			const requests = pendingRequestCount(status);
			if (requests > 0) return m.sync_join_requests({ count: requests });
			// Before retrying: a device too full of changes it cannot read retries until updated.
			if (status.needsUpdate) return m.sync_action_needed();
			if (status.retrying) return m.sync_retrying();
			if (status.needsSetup) return m.sync_action_needed();
			if (status.missingHistory) return m.sync_gap();
			const { count, total } = delivery(status);
			if (!total && status.mode === 'direct_arti') return m.sync_waiting();
			if (status.pending)
				return count && count < total ? m.sync_count({ count, total }) : m.sync_saved();
			if (!total) return m.sync_waiting();
			if (delivered(status)) return m.sync_synced();
			if (count) return m.sync_count({ count, total });
			return status.mode === 'always_available_dropbox' && status.uploadedAt !== null
				? m.sync_uploaded()
				: m.sync_unknown();
		}
	}
}

export function activeSyncReadout(status: SyncStatus, now = Date.now()): string {
	if (status.needsUpdate) return navSyncLabel(status);
	if (status.retrying) return m.sync_retrying();
	if (status.pending || status.needsSetup || status.missingHistory) return navSyncLabel(status);
	if (status.mode === 'direct_arti') {
		const reachable = reachablePeerCount(status);
		if (reachable > 0) return m.sync_direct_reachable({ count: reachable });
	}
	if (!delivered(status)) return navSyncLabel(status);
	if (status.confirmedAt !== null) {
		return m.sync_synced_relative({ time: relativeTime(status.confirmedAt, now) });
	}
	return m.sync_synced();
}

export function switcherSyncSubtitle(summary: WorksiteSyncSummary | undefined): string {
	if (!summary || summary.mode === 'off') return m.sync_subtitle_local();
	switch (summary.lifecycleState) {
		case 'disconnected_after_restore':
			return m.sync_subtitle_restored();
		case 'peer_conflict_halted':
			return m.sync_subtitle_conflict();
		case 'needs_relink':
			return m.sync_needs_attention();
		case 'revoked':
			return m.sync_device_removed();
		case 'active': {
			if (summary.pendingRequests > 0) {
				return m.sync_join_requests({ count: summary.pendingRequests });
			}
			if (summary.mode === 'always_available_dropbox') {
				return m.sync_subtitle_dropbox({ count: summary.activeCount });
			}
			if (summary.mode === 'direct_arti') {
				return m.sync_subtitle_direct({ count: summary.activeCount });
			}
			return m.sync_subtitle_local();
		}
	}
}

/** A short relative time for a unix-seconds timestamp. */
export function relativeTime(seconds: number, now = Date.now()): string {
	return formatRelativeTime(new Date(seconds * 1000).toISOString(), now);
}

export function peerMembershipLabel(state: 'member' | 'pending' | 'removed'): string {
	switch (state) {
		case 'member':
			return m.sync_role_member();
		case 'pending':
			return m.sync_role_awaiting_approval();
		case 'removed':
			return m.sync_role_removed();
	}
}

export function peerVerificationLabel(peer: {
	thisComputer: boolean;
	safetyNumber?: string | null;
}): string {
	if (peer.thisComputer) return m.sync_this();
	if (peer.safetyNumber) return m.sync_verification_compare();
	return m.sync_verification_none();
}

export function peerDeliveryLabel(peer: SyncPeer, confirmedIds: readonly string[]): string {
	if (peer.thisComputer) return m.sync_this();
	return confirmedIds.includes(peer.deviceId) ? m.sync_synced() : m.sync_unknown();
}

export function peerActivityLabel(peer: SyncPeer, now = Date.now()): string {
	if (peer.reachable) return m.sync_reachable();
	if (peer.lastSeenAt !== null)
		return m.sync_last_seen({ time: relativeTime(peer.lastSeenAt, now) });
	return m.sync_activity_none();
}

export function relativeTimestamp(seconds: number | null, now = Date.now()): string {
	if (seconds === null) return m.sync_activity_none();
	return relativeTime(seconds, now);
}
