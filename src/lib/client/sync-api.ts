import { isTauriTransport } from './transport.ts';
import { syncModes, syncLifecycle } from '#lib/domain-vocabulary.ts';
import { isRecord } from './api-decode.ts';
import { requestJson, jsonInit } from './request-json.ts';
import type { SyncAccount } from './generated/SyncAccount.ts';
import type { SyncCommand } from './generated/SyncCommand.ts';
import type { SyncInvitePreview } from './generated/SyncInvitePreview.ts';
import type { SyncReply } from './generated/SyncReply.ts';
import type { SyncStatus } from './generated/SyncStatus.ts';
import type { WorksiteSyncSummary } from './generated/WorksiteSyncSummary.ts';

const invalid = () => 'sync_invalid_response';
function nullable(value: unknown): value is string | null {
	return value === null || typeof value === 'string';
}
function strings(value: unknown): value is string[] {
	return Array.isArray(value) && value.every((item) => typeof item === 'string');
}
function nonNegativeInteger(value: unknown): value is number {
	return typeof value === 'number' && Number.isInteger(value) && value >= 0;
}
function optionalNumber(value: unknown): value is number | null {
	return value === null || (typeof value === 'number' && Number.isFinite(value));
}
function isMode(value: unknown) {
	return syncModes.some((m) => m === value);
}
function isLifecycle(value: unknown) {
	return syncLifecycle.some((l) => l === value);
}
function isSummary(value: unknown): value is WorksiteSyncSummary {
	return (
		isRecord(value) &&
		typeof value.worksiteId === 'string' &&
		isMode(value.mode) &&
		isLifecycle(value.lifecycleState) &&
		nonNegativeInteger(value.activeCount) &&
		nonNegativeInteger(value.pendingRequests)
	);
}
function isPreview(value: unknown): value is SyncInvitePreview {
	return (
		isRecord(value) &&
		isMode(value.mode) &&
		typeof value.worksiteName === 'string' &&
		typeof value.inviterName === 'string' &&
		typeof value.expiresAt === 'number' &&
		Number.isFinite(value.expiresAt) &&
		typeof value.expired === 'boolean'
	);
}
export function decodeSyncAccount(v: unknown): SyncAccount {
	if (
		!isRecord(v) ||
		typeof v.configured !== 'boolean' ||
		!nullable(v.accountId) ||
		!nullable(v.email) ||
		!nullable(v.deviceName) ||
		!Array.isArray(v.worksites) ||
		!v.worksites.every(isSummary)
	)
		throw new Error(invalid());
	return v as SyncAccount;
}
export function decodeSyncStatus(v: unknown): SyncStatus {
	if (
		!isRecord(v) ||
		typeof v.worksiteId !== 'string' ||
		!isMode(v.mode) ||
		!isLifecycle(v.lifecycleState) ||
		!nonNegativeInteger(v.epoch) ||
		!optionalNumber(v.lastSyncedAt) ||
		!strings(v.confirmed) ||
		!nonNegativeInteger(v.queued) ||
		typeof v.missingHistory !== 'boolean' ||
		!nullable(v.review) ||
		typeof v.needsSetup !== 'boolean' ||
		typeof v.needsUpdate !== 'boolean' ||
		!optionalNumber(v.uploadedAt) ||
		!optionalNumber(v.confirmedAt) ||
		!nullable(v.deviceId) ||
		!nullable(v.deviceName) ||
		!Array.isArray(v.peers) ||
		!v.peers.every(
			(peer) =>
				isRecord(peer) &&
				typeof peer.deviceId === 'string' &&
				typeof peer.deviceName === 'string' &&
				typeof peer.thisComputer === 'boolean' &&
				optionalNumber(peer.lastSeenAt) &&
				typeof peer.reachable === 'boolean'
		) ||
		!Array.isArray(v.revokedPeers) ||
		!v.revokedPeers.every(
			(peer) =>
				isRecord(peer) && typeof peer.deviceId === 'string' && typeof peer.deviceName === 'string'
		) ||
		typeof v.pending !== 'boolean' ||
		typeof v.retrying !== 'boolean' ||
		!Array.isArray(v.invites) ||
		!v.invites.every(
			(i) =>
				isRecord(i) &&
				typeof i.inviteId === 'string' &&
				nullable(i.target) &&
				nullable(i.requester) &&
				nullable(i.requesterName) &&
				nullable(i.safetyNumber) &&
				nullable(i.ticket) &&
				typeof i.expiresAt === 'number' &&
				Number.isFinite(i.expiresAt)
		) ||
		!Array.isArray(v.conflictBranches) ||
		!v.conflictBranches.every(
			(branch) =>
				isRecord(branch) &&
				typeof branch.canAdopt === 'boolean' &&
				typeof branch.branchId === 'string' &&
				typeof branch.safetyNumber === 'string' &&
				typeof branch.signerDeviceId === 'string' &&
				typeof branch.signerDeviceName === 'string' &&
				strings(branch.revokedDeviceIds) &&
				strings(branch.revokedDeviceNames)
		)
	)
		throw new Error(invalid());
	return v as SyncStatus;
}
export function decodeSyncReply(v: unknown): SyncReply {
	if (
		!isRecord(v) ||
		!nullable(v.ticket) ||
		!nullable(v.worksiteId) ||
		typeof v.pending !== 'boolean' ||
		!(v.expiresAt === null || Number.isFinite(v.expiresAt)) ||
		!nullable(v.safetyNumber) ||
		!(v.preview === null || isPreview(v.preview))
	)
		throw new Error(invalid());
	return v as SyncReply;
}
export function syncAccount() {
	return requestJson('/api/sync/account', {}, invalid, decodeSyncAccount);
}
export function syncStatus() {
	return requestJson('/api/sync/status', {}, invalid, decodeSyncStatus);
}
export function syncAction(command: SyncCommand) {
	return requestJson('/api/sync', jsonInit('POST', command), invalid, decodeSyncReply);
}

/** One event for native commits and the offline browser fixture. */
export async function listenForSync(updated: (id: string, deliveryOnly?: boolean) => void) {
	const name = 'wobble://sync-updated';
	const receive = (data: unknown) => {
		if (isRecord(data) && typeof data.worksiteId === 'string') updated(data.worksiteId);
	};
	if (isTauriTransport()) {
		const { listen } = await import('@tauri-apps/api/event');
		const stop = await listen(name, (e) => receive(e.payload));
		try {
			const status = await listen('wobble://sync-delivery', ({ payload }) => {
				if (isRecord(payload) && typeof payload.worksiteId === 'string')
					updated(payload.worksiteId, true);
			});
			return () => {
				stop();
				status();
			};
		} catch (error) {
			stop();
			throw error;
		}
	}
	const handler = (event: Event) => {
		if (event instanceof CustomEvent) receive(event.detail);
	};
	window.addEventListener(name, handler);
	return () => window.removeEventListener(name, handler);
}
