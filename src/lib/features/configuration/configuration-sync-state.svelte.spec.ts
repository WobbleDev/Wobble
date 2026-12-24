import { describe, expect, it, vi } from 'vitest';
import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
import {
	createConfigurationSyncState,
	type ConfigurationSyncForm
} from './configuration-sync-state.svelte.ts';

function setup(options?: {
	mode?: SyncStatus['mode'];
	accountId?: string | null;
	deviceName?: string | null;
}) {
	let currentNow = 10_000;
	let fireTick = () => {};
	const status: SyncStatus = {
		worksiteId: 'ws-1',
		mode: options?.mode ?? 'always_available_dropbox',
		lifecycleState: 'active',
		epoch: 2,
		lastSyncedAt: 9,
		deviceId: 'dev-self',
		deviceName: options?.deviceName ?? 'Kitchen MacBook',
		peers: [],
		revokedPeers: [],
		invites: [],
		confirmed: [],
		queued: 0,
		missingHistory: false,
		confirmedAt: null,
		uploadedAt: null,
		review: null,
		needsSetup: false,
		needsUpdate: false,
		conflictBranches: [],
		pending: false,
		retrying: false
	};
	const account: SyncAccount = {
		configured: true,
		accountId: options?.accountId === undefined ? 'dbid:1' : options.accountId,
		email: null,
		deviceName: 'Kitchen MacBook',
		worksites: []
	};
	const form: ConfigurationSyncForm = {
		mode: 'off',
		busy: false,
		error: '',
		ticket: '',
		account,
		run: vi.fn(async () => {}),
		linkAndEnable: vi.fn(async () => {}),
		renameDevice: vi.fn(async () => true),
		clearInvite: vi.fn()
	};
	const copyText = vi.fn(async () => {});
	const ui = createConfigurationSyncState({
		status: () => status,
		account: () => account,
		form,
		copyText,
		now: () => currentNow,
		subscribeTick: (tick) => {
			fireTick = tick;
			return () => {};
		}
	});
	return {
		ui,
		form,
		copyText,
		advance: (ms: number) => {
			currentNow += ms;
			fireTick();
		}
	};
}

describe('createConfigurationSyncState', () => {
	it('ticks the injected clock', () => {
		const { ui, advance } = setup();
		const stop = ui.start();
		expect(ui.now).toBe(10_000);
		advance(5_000);
		expect(ui.now).toBe(15_000);
		stop();
	});

	it('requires a target for Dropbox invites and auto-generates for Direct Sync', async () => {
		const dropbox = setup({ mode: 'always_available_dropbox' });
		dropbox.ui.openInvite();
		expect(dropbox.form.clearInvite).toHaveBeenCalledOnce();
		expect(dropbox.form.run).not.toHaveBeenCalled();

		await dropbox.ui.createInvite();
		expect(dropbox.form.run).not.toHaveBeenCalled();

		dropbox.ui.inviteTarget = '  peer@example.test ';
		await dropbox.ui.createInvite();
		expect(dropbox.form.run).toHaveBeenCalledWith({
			action: 'invite',
			target: 'peer@example.test'
		});

		const direct = setup({ mode: 'direct_arti' });
		direct.ui.openInvite();
		expect(direct.form.run).toHaveBeenCalledWith({ action: 'invite', target: '' });
	});

	it('arms revoke only when the typed name matches and closes on success', async () => {
		const { ui, form } = setup();
		const peer: SyncPeer = {
			deviceId: 'dev-2',
			deviceName: "Maya's Laptop",
			thisComputer: false,
			lastSeenAt: null,
			reachable: false
		};
		ui.openRevoke(peer);
		expect(ui.revokeArmed).toBe(false);

		ui.revokeTyped = 'Maya';
		await ui.confirmRevoke();
		expect(form.run).not.toHaveBeenCalled();

		ui.revokeTyped = "  Maya's Laptop  ";
		expect(ui.revokeArmed).toBe(true);
		await ui.confirmRevoke();
		expect(form.run).toHaveBeenCalledWith({ action: 'revoke', deviceId: 'dev-2' });
		expect(ui.revoking).toBeNull();
	});

	it('validates inline rename and reports copy failures', async () => {
		const { ui, form, copyText } = setup({ deviceName: 'Office Mac' });
		ui.startRename();
		expect(ui.renameOpen).toBe(true);
		expect(ui.renameValue).toBe('Office Mac');

		ui.renameValue = '   ';
		await ui.saveRename();
		expect(form.renameDevice).not.toHaveBeenCalled();
		expect(ui.renameError).not.toBe('');

		ui.renameValue = 'Union Hall';
		await ui.saveRename();
		expect(form.renameDevice).toHaveBeenCalledWith('Union Hall');
		expect(ui.renameOpen).toBe(false);

		await ui.copyInvite('inv-1', 'wobble-invite://aa');
		expect(copyText).toHaveBeenCalledWith('wobble-invite://aa');
		expect(ui.copiedInviteId).toBe('inv-1');

		copyText.mockRejectedValueOnce(new Error('denied'));
		await ui.copyInvite('inv-2', 'wobble-invite://bb');
		expect(form.error).not.toBe('');
	});

	it('chains Dropbox linking when enabling unlinked Always-Available Sync', async () => {
		const unlinked = setup({ accountId: null });
		unlinked.form.mode = 'always_available_dropbox';
		await unlinked.ui.enableSelected();
		expect(unlinked.form.linkAndEnable).toHaveBeenCalledOnce();

		const linked = setup({ accountId: 'dbid:1' });
		linked.form.mode = 'always_available_dropbox';
		await linked.ui.enableSelected();
		expect(linked.form.run).toHaveBeenCalledWith({
			action: 'enable',
			mode: 'always_available_dropbox'
		});
	});
});
