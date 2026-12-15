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
			if (status.retrying || status.pending || pendingRequestCount(status) > 0) return 'warning';
			return 'success';
	}
}

export function navSyncLabel(status: SyncStatus | undefined): string {
	if (!status || status.mode === 'off') return m.sync_local();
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
			if (status.retrying) return m.sync_retrying();
			if (status.pending) return m.sync_syncing();
			return m.sync_synced();
		}
	}
}

export function activeSyncReadout(status: SyncStatus, now = Date.now()): string {
	if (status.retrying) return m.sync_retrying();
	if (status.pending) return m.sync_syncing();
	if (status.mode === 'direct_arti') {
		const reachable = reachablePeerCount(status);
		if (reachable > 0) return m.sync_direct_reachable({ count: reachable });
	}
	if (status.lastSyncedAt !== null) {
		return m.sync_synced_relative({ time: relativeTime(status.lastSyncedAt, now) });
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

export function peerActivityLabel(peer: SyncPeer, now = Date.now()): string {
	if (peer.reachable) return m.sync_reachable();
	if (peer.lastSeenAt !== null)
		return m.sync_last_seen({ time: relativeTime(peer.lastSeenAt, now) });
	return m.sync_not_seen();
}

export function relativeTimestamp(seconds: number | null, now = Date.now()): string {
	if (seconds === null) return m.sync_not_seen();
	return relativeTime(seconds, now);
}
