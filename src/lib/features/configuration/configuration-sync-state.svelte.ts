import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
import type { SyncConflictBranch } from '#lib/client/generated/SyncConflictBranch.ts';
import type { SyncMode } from '#lib/client/generated/SyncMode.ts';
import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import { m } from '#lib/paraglide/messages.js';
import {
	createAdoptionSnapshot,
	isAdoptionSnapshotFresh,
	type AdoptionSnapshot
} from './recovery-comparison.ts';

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

	let now = $state(readNow());
	let turnOffOpen = $state(false);
	let inviteOpen = $state(false);
	let inviteTarget = $state('');
	let copiedInviteId = $state('');
	let renameOpen = $state(false);
	let renameValue = $state('');
	let renameError = $state('');
	let revoking = $state<SyncPeer | null>(null);
	let revokeTyped = $state('');
	let restoredChoice = $state<'local' | 'reconnect' | 'new' | null>(null);
	let adoption = $state<AdoptionSnapshot>();
	let adoptionBranch = $state<SyncConflictBranch>();

	const revokeArmed = $derived(revoking !== null && revokeTyped.trim() === revoking.deviceName);
	const adoptionFresh = $derived(isAdoptionSnapshotFresh(adoption, host.status()));

	function start() {
		now = readNow();
		if (host.subscribeTick) {
			return host.subscribeTick(() => {
				now = readNow();
			});
		}
		let timer: ReturnType<typeof setInterval> | null = null;
		let currentMs = 0;
		const stop = $effect.root(() => {
			$effect(() => {
				const status = host.status();
				const nextMs =
					!status || status.mode === 'off'
						? 0
						: inviteOpen || status.invites.some((invite) => invite.requester === null)
							? 1000
							: 60_000;
				if (nextMs === currentMs) return;
				if (timer !== null) {
					clearInterval(timer);
					timer = null;
				}
				currentMs = nextMs;
				if (nextMs > 0) {
					timer = setInterval(() => {
						now = readNow();
					}, nextMs);
				}
			});
		});
		return () => {
			stop();
			if (timer !== null) clearInterval(timer);
		};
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
		host.form.error = '';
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

	function openAdoption(branch: SyncConflictBranch) {
		const status = host.status();
		if (!status) return;
		const snapshot = createAdoptionSnapshot(status, branch);
		if (!snapshot) return;
		host.form.error = '';
		adoption = snapshot;
		adoptionBranch = branch;
	}

	function closeAdoption() {
		adoption = undefined;
		adoptionBranch = undefined;
	}

	async function confirmAdoption() {
		if (!adoption || !isAdoptionSnapshotFresh(adoption, host.status())) return;
		const target = adoption;
		await host.form.run({ action: 'adopt', branch: target.branchId, review: target.review });
		if (!host.form.error) closeAdoption();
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
		enableSelected,
		acknowledge,
		openAdoption,
		closeAdoption,
		confirmAdoption,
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
		},
		get adoption() {
			return adoption;
		},
		get adoptionBranch() {
			return adoptionBranch;
		},
		get adoptionFresh() {
			return adoptionFresh;
		}
	};
}
