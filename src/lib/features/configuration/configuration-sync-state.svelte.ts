import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
import type { SyncMode } from '#lib/client/generated/SyncMode.ts';
import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';

export type ConfigurationSyncForm = {
	mode: SyncMode;
	readonly busy: boolean;
	error: string;
	readonly ticket: string;
	readonly account: SyncAccount | undefined;
	run: (command: SyncCommand) => Promise<void>;
	linkAndEnable: () => Promise<void>;
	renameDevice: (name: string) => Promise<boolean>;
	clearInvite: () => void;
};

/**
 * Non-visual dialog, inline rename, revoke confirmation, invite copy, and clock state for
 * Configuration → Sync.
 */
export function createConfigurationSyncState(host: {
	status: () => SyncStatus | undefined;
	account: () => SyncAccount | undefined;
	form: ConfigurationSyncForm;
	copyText: (text: string) => Promise<void>;
	now?: () => number;
	subscribeTick?: (tick: () => void) => () => void;
}) {
	const readNow = host.now ?? (() => Date.now());
	const subscribeTick =
		host.subscribeTick ??
		((tick: () => void) => {
			const timer = setInterval(tick, 1000);
			return () => clearInterval(timer);
		});

	let now = $state(readNow());
	let turnOffOpen = $state(false);
	let inviteOpen = $state(false);
	let joinOpen = $state(false);
	let joinReplace = $state(false);
	let inviteTarget = $state('');
	let copiedInviteId = $state('');
	let renameOpen = $state(false);
	let renameValue = $state('');
	let renameError = $state('');
	let revoking = $state<SyncPeer | null>(null);
	let revokeTyped = $state('');
	let restoredChoice = $state<'local' | 'reconnect' | 'new' | null>(null);

	const revokeArmed = $derived(revoking !== null && revokeTyped.trim() === revoking.deviceName);

	function start() {
		now = readNow();
		return subscribeTick(() => {
			now = readNow();
		});
	}

	function openInvite() {
		host.form.clearInvite();
		host.form.error = '';
		inviteTarget = '';
		inviteOpen = true;
		if (host.status()?.mode === 'direct_arti') {
			void host.form.run({ action: 'invite', target: '' });
		}
	}

	async function createInvite() {
		const mode = host.status()?.mode;
		const target = mode === 'direct_arti' ? '' : inviteTarget.trim();
		if (mode === 'always_available_dropbox' && !target) return;
		await host.form.run({ action: 'invite', target });
	}

	async function copyInvite(id: string, ticket: string | null) {
		if (!ticket) return;
		try {
			await host.copyText(ticket);
			copiedInviteId = id;
		} catch {
			host.form.error = m.sync_copy_failed();
		}
	}

	function startRename() {
		renameValue = host.status()?.deviceName ?? '';
		renameError = '';
		renameOpen = true;
	}

	async function saveRename() {
		if (!renameValue.trim()) {
			renameError = m.sync_rename_failed();
			return;
		}
		const ok = await host.form.renameDevice(renameValue);
		if (ok) {
			renameOpen = false;
			renameError = '';
		} else {
			renameError = host.form.error || m.sync_rename_failed();
		}
	}

	function openRevoke(peer: SyncPeer) {
		revokeTyped = '';
		revoking = peer;
	}

	function closeRevoke() {
		revoking = null;
		revokeTyped = '';
	}

	async function confirmRevoke() {
		if (!revoking || !revokeArmed) return;
		const peer = revoking;
		await host.form.run({ action: 'revoke', deviceId: peer.deviceId });
		if (!host.form.error) revoking = null;
	}

	function openReconnect() {
		joinReplace = true;
		joinOpen = true;
	}

	function openJoin() {
		joinReplace = false;
		joinOpen = true;
	}

	async function enableSelected() {
		const mode = host.form.mode;
		if (!mode || mode === 'off') return;
		if (mode === 'always_available_dropbox' && !host.account()?.accountId) {
			await host.form.linkAndEnable();
		} else {
			await host.form.run({ action: 'enable', mode });
		}
	}

	async function acknowledge() {
		await host.form.run({ action: 'acknowledge' });
	}

	return {
		start,
		openInvite,
		createInvite,
		copyInvite,
		startRename,
		saveRename,
		openRevoke,
		closeRevoke,
		confirmRevoke,
		openReconnect,
		openJoin,
		enableSelected,
		acknowledge,
		get now() {
			return now;
		},
		get turnOffOpen() {
			return turnOffOpen;
		},
		set turnOffOpen(value: boolean) {
			turnOffOpen = value;
		},
		get inviteOpen() {
			return inviteOpen;
		},
		set inviteOpen(value: boolean) {
			inviteOpen = value;
		},
		get joinOpen() {
			return joinOpen;
		},
		set joinOpen(value: boolean) {
			joinOpen = value;
		},
		get joinReplace() {
			return joinReplace;
		},
		get inviteTarget() {
			return inviteTarget;
		},
		set inviteTarget(value: string) {
			inviteTarget = value;
		},
		get copiedInviteId() {
			return copiedInviteId;
		},
		get renameOpen() {
			return renameOpen;
		},
		set renameOpen(value: boolean) {
			renameOpen = value;
		},
		get renameValue() {
			return renameValue;
		},
		set renameValue(value: string) {
			renameValue = value;
		},
		get renameError() {
			return renameError;
		},
		get revoking() {
			return revoking;
		},
		get revokeTyped() {
			return revokeTyped;
		},
		set revokeTyped(value: string) {
			revokeTyped = value;
		},
		get revokeArmed() {
			return revokeArmed;
		},
		get restoredChoice() {
			return restoredChoice;
		},
		set restoredChoice(value: 'local' | 'reconnect' | 'new' | null) {
			restoredChoice = value;
		}
	};
}
