import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';

export const worksiteSyncKey = Symbol('worksite-sync');
export type WorksiteSync = ReturnType<typeof createWorksiteSync>;

export function createWorksiteSync(host: {
	active: () => string;
	status: () => Promise<SyncStatus>;
	listen: (notify: (id: string) => void) => Promise<() => void>;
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
		function notify(id: string) {
			if (!id || id !== host.active() || stopped) return;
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
	return {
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
			if (failed || status.retrying) return m.sync_retrying();
			return status.pending ? m.sync_syncing() : m.sync_synced();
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
