import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';

export const worksiteSyncKey = Symbol('worksite-sync');
export type WorksiteSync = ReturnType<typeof createWorksiteSync>;

export function createWorksiteSync(host: {
	active: () => string;
	status: () => Promise<SyncStatus>;
	listen: (notify: (id: string, deliveryOnly?: boolean) => void) => Promise<() => void>;
	refresh: (stillActive: () => boolean) => Promise<void>;
}) {
	let status = $state.raw<SyncStatus>();
	let failed = $state(false);
	let generation = 0;
	async function load() {
		const version = ++generation;
		const id = host.active();
		if (status?.worksiteId !== id) status = undefined;
		try {
			const next = await host.status();
			if (version === generation && id === host.active() && next.worksiteId === id) {
				status = next;
				failed = false;
			}
		} catch {
			if (version === generation) failed = true;
		}
	}
	function start() {
		let stopped = false;
		let release: (() => void) | undefined;
		let timer: ReturnType<typeof setTimeout> | undefined;
		function notify(id: string, deliveryOnly = false) {
			if (!id || id !== host.active() || stopped) return;
			if (deliveryOnly) {
				void load();
				return;
			}
			clearTimeout(timer);
			timer = setTimeout(() => {
				if (stopped || id !== host.active()) return;
				void load();
				void host
					.refresh(() => !stopped && id === host.active())
					.catch(() => {
						failed = true;
					});
			}, 100);
		}
		void host
			.listen(notify)
			.then((stop) => {
				if (stopped) stop();
				else release = stop;
			})
			.catch(() => {
				failed = true;
			});
		return () => {
			stopped = true;
			clearTimeout(timer);
			generation++;
			release?.();
		};
	}
	function delivery(s: SyncStatus) {
		const peers = s.active.filter((id) => id !== s.deviceId);
		return { count: peers.filter((id) => s.confirmed.includes(id)).length, total: peers.length };
	}
	return {
		get counts() {
			return status ? delivery(status) : { count: 0, total: 0 };
		},
		time(value: number | null) {
			return value === null
				? m.sync_unknown()
				: new Intl.DateTimeFormat(undefined, { dateStyle: 'short', timeStyle: 'short' }).format(
						value * 1000
					);
		},
		start,
		load,
		get status() {
			return status;
		},
		get failed() {
			return failed;
		},
		get label() {
			if (status?.lifecycleState !== 'active') return m.sync_action_needed();
			if (status.needsSetup) return m.sync_action_needed();
			if (status.missingHistory) return m.sync_gap();
			const { count, total } = delivery(status);
			if (!total && status.mode === 'direct_arti') return m.sync_waiting();
			if (failed || status.retrying) return m.sync_retrying();
			if (status.pending)
				return count && count < total ? m.sync_count({ count, total }) : m.sync_saved();
			if (!total) return m.sync_waiting();
			if (count === total) return m.sync_synced();
			if (count) return m.sync_count({ count, total });
			return status.mode === 'always_available_dropbox' && status.uploadedAt !== null
				? m.sync_uploaded()
				: m.sync_unknown();
		},
		get notice() {
			switch (status?.lifecycleState) {
				case 'needs_relink':
					return m.sync_relink();
				case 'disconnected_after_restore':
					return m.sync_restored();
				case 'peer_conflict_halted':
					return m.sync_conflict();
				case 'revoked':
					return m.sync_revoked();
				default:
					return '';
			}
		}
	};
}
