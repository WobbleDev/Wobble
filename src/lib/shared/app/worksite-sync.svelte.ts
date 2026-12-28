import { isAppLockedError } from './app-lock.svelte.ts';
import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
import type { SyncReply } from '#lib/client/generated/SyncReply.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';
import { createJoinProgress } from '#lib/shared/sync/join-progress.svelte.ts';
import { navSyncLabel, delivery } from '#lib/shared/sync/status-summary.ts';

export const worksiteSyncKey = Symbol('worksite-sync');
export type WorksiteSync = ReturnType<typeof createWorksiteSync>;

export function createWorksiteSync(host: {
	active: () => string;
	loaded?: () => string;
	status: () => Promise<SyncStatus>;
	account: () => Promise<SyncAccount>;
	action?: (command: SyncCommand) => Promise<SyncReply>;
	activate?: (id: string) => Promise<void>;
	listen: (notify: (id: string, deliveryOnly?: boolean) => void) => Promise<() => void>;
	refresh: (stillActive: () => boolean) => Promise<void>;
	isLocked?: () => boolean;
}) {
	const joinProgress = createJoinProgress();
	let status = $state.raw<SyncStatus>();
	let account = $state.raw<SyncAccount>();
	let failed = $state(false);
	let generation = 0;
	let pendingSyncReload = false;
	let pendingDeliveryReload = false;
	async function loadAccount() {
		if (host.isLocked?.()) return;
		try {
			account = await host.account();
		} catch {
			// The status read owns the visible failure; account metadata can stay absent.
		}
	}
	async function loadStatus(deliveryOnly = false) {
		if (host.isLocked?.()) {
			pendingDeliveryReload = true;
			return;
		}
		const version = ++generation;
		const id = host.active();
		if (status?.worksiteId !== id) {
			status = undefined;
			failed = false;
		}
		try {
			const [next] = await Promise.all([
				id ? host.status() : Promise.resolve(undefined),
				deliveryOnly ? undefined : loadAccount()
			]);
			if (version === generation && id === host.active()) {
				failed = Boolean(id && next?.worksiteId !== id);
				if (!failed) status = next;
			}
		} catch (error) {
			if (isAppLockedError(error)) {
				pendingDeliveryReload = true;
				return;
			}
			if (version === generation) failed = true;
		}
	}
	function flushAfterUnlock() {
		const needRefresh = pendingSyncReload;
		const needDelivery = pendingDeliveryReload;
		pendingSyncReload = false;
		pendingDeliveryReload = false;
		if (!needRefresh && !needDelivery) return;
		const id = host.active();
		void loadStatus(!needRefresh);
		if (needRefresh && id) {
			void host
				.refresh(() => id === host.active())
				.catch((error) => {
					if (!isAppLockedError(error)) failed = true;
				});
		}
	}
	function start() {
		let stopped = false;
		let release: (() => void) | undefined;
		let timer: ReturnType<typeof setTimeout> | undefined;
		void loadAccount();
		function notify(id: string, deliveryOnly = false) {
			if (!id || id !== host.active() || stopped) return;
			if (host.isLocked?.()) {
				if (deliveryOnly) pendingDeliveryReload = true;
				else pendingSyncReload = true;
				return;
			}
			if (deliveryOnly) {
				void loadStatus(true);
				return;
			}
			clearTimeout(timer);
			timer = setTimeout(() => {
				if (stopped || id !== host.active()) return;
				if (host.isLocked?.()) {
					pendingSyncReload = true;
					return;
				}
				void loadStatus();
				void host
					.refresh(() => !stopped && id === host.active())
					.catch((error) => {
						if (isAppLockedError(error)) {
							pendingSyncReload = true;
							return;
						}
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
		load: () => loadStatus(),
		flushAfterUnlock,
		loadAccount,
		readAccount() {
			return host.account();
		},
		runAction(command: SyncCommand) {
			if (!host.action) {
				return Promise.reject(new Error('Sync action host not configured.'));
			}
			return host.action(command);
		},
		activateWorksite(id: string) {
			if (!host.activate) {
				return Promise.resolve();
			}
			return host.activate(id);
		},
		activeWorksiteId() {
			return host.active();
		},
		loadedWorksiteId() {
			return host.loaded ? host.loaded() : host.active();
		},
		joinProgress,
		get status() {
			return status;
		},
		get account() {
			return account;
		},
		get failed() {
			return failed;
		},
		get label() {
			if (!status) return failed ? m.sync_unknown() : m.common_loading();
			if (failed && status.lifecycleState === 'active') return m.sync_unknown();
			return navSyncLabel(status);
		},
		get notice() {
			switch (status?.lifecycleState) {
				case 'active':
					return status.needsUpdate ? m.sync_update_needed() : '';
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
