import { isTauriTransport } from './transport.ts';
import { syncModes, syncLifecycle } from '#lib/domain-vocabulary.ts';
import { isRecord } from './api-decode.ts';
import { requestJson, jsonInit } from './request-json.ts';
import type { SyncAccount } from './generated/SyncAccount.ts';
import type { SyncCommand } from './generated/SyncCommand.ts';
import type { SyncReply } from './generated/SyncReply.ts';
import type { SyncStatus } from './generated/SyncStatus.ts';

const invalid = () => 'sync_invalid_response';
function nullable(value: unknown) {
	return value === null || typeof value === 'string';
}
function strings(value: unknown) {
	return Array.isArray(value) && value.every((item) => typeof item === 'string');
}
export function syncAccount() {
	return requestJson('/api/sync/account', {}, invalid, (v): SyncAccount => {
		if (!isRecord(v) || typeof v.configured !== 'boolean' || !nullable(v.accountId))
			throw new Error(invalid());
		return v as SyncAccount;
	});
}
export function syncStatus() {
	return requestJson('/api/sync/status', {}, invalid, (v): SyncStatus => {
		if (
			!isRecord(v) ||
			typeof v.worksiteId !== 'string' ||
			!syncModes.some((m) => m === v.mode) ||
			!syncLifecycle.some((l) => l === v.lifecycleState) ||
			!nullable(v.deviceId) ||
			!strings(v.active) ||
			!strings(v.revoked) ||
			!strings(v.branches) ||
			!strings(v.confirmed) ||
			!Number.isSafeInteger(v.queued) ||
			typeof v.missingHistory !== 'boolean' ||
			!nullable(v.review) ||
			typeof v.needsSetup !== 'boolean' ||
			![v.uploadedAt, v.confirmedAt].every((t) => t === null || Number.isFinite(t)) ||
			typeof v.pending !== 'boolean' ||
			typeof v.retrying !== 'boolean' ||
			!Array.isArray(v.invites) ||
			!v.invites.every(
				(i) =>
					isRecord(i) &&
					typeof i.inviteId === 'string' &&
					nullable(i.target) &&
					nullable(i.requester) &&
					Number.isFinite(i.expiresAt)
			)
		)
			throw new Error(invalid());
		return v as SyncStatus;
	});
}
export function syncAction(command: SyncCommand) {
	return requestJson('/api/sync', jsonInit('POST', command), invalid, (v): SyncReply => {
		if (
			!isRecord(v) ||
			!nullable(v.ticket) ||
			!nullable(v.worksiteId) ||
			typeof v.pending !== 'boolean' ||
			!(v.expiresAt === null || Number.isFinite(v.expiresAt))
		)
			throw new Error(invalid());
		return v as SyncReply;
	});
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
