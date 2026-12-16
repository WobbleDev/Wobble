import { ApiError } from '#lib/client/api-error.ts';
import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncMode } from '#lib/client/generated/SyncMode.ts';
import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
import type { SyncReply } from '#lib/client/generated/SyncReply.ts';
import { m } from '#lib/paraglide/messages.js';
import { copyText } from './copy-text.ts';

function guidance(error: unknown) {
	switch (error instanceof ApiError ? error.code : '') {
		case 'sync_invalid_ticket':
			return m.sync_invalid();
		case 'sync_invite_expired':
			return m.sync_expired();
		case 'email_unverified':
			return m.sync_unverified();
		case 'email_mismatch':
			return m.sync_mismatch();
		case 'sync_missing_account':
			return m.sync_relink();
		case 'sync_invite_revoked':
			return m.sync_withdrawn();
		default:
			return m.sync_error();
	}
}

export function createSyncControls(host: {
	account: () => Promise<SyncAccount>;
	action: (command: SyncCommand) => Promise<SyncReply>;
	reload: () => Promise<void>;
	activate: (id: string) => Promise<void>;
}) {
	let account = $state.raw<SyncAccount>();
	let busy = $state(false);
	let error = $state('');
	let ticket = $state('');
	let proof = $state('');
	function joinPrompt(value: string, replace: boolean) {
		const code = value.trim();
		const tag = code.slice('wobble-invite://'.length, 'wobble-invite://'.length + 2);
		if (!/^wobble-invite:\/\/(?:[0-9a-f]{2}){1,4096}$/.test(code) || !['01', '02'].includes(tag)) {
			error = m.sync_invalid();
			return;
		}
		// Rust checks the selected mode against the decoded invite before connecting.
		const consent = tag === '01' ? 'direct_arti' : 'always_available_dropbox';
		const info =
			consent === 'direct_arti'
				? m.sync_direct_body()
				: m.sync_permission() + ' ' + (account?.accountId ?? '');
		return {
			command: { action: 'join', ticket: code, replace, consent } as const,
			title: replace ? m.sync_replace() : m.sync_submit(),
			body: info + (replace ? ' ' + m.sync_replace_body() : '')
		};
	}
	let expiry = $state(0);
	let copied = $state(false);
	let submitted = $state('');
	let now = $state(Date.now());
	let mode = $state<SyncMode>('off');
	async function load() {
		try {
			account = await host.account();
		} catch (e) {
			error = guidance(e);
		}
	}
	async function run(command: SyncCommand) {
		if (busy) return;
		if (
			command.action === 'join' &&
			!/^wobble-invite:\/\/(?:[0-9a-f]{2}){1,4096}$/.test(command.ticket)
		) {
			error = m.sync_invalid();
			return;
		}
		busy = true;
		error = '';
		try {
			const result = await host.action(command);
			if (command.action === 'exportEvidence') proof = result.ticket ?? '';
			else ticket = result.ticket ?? '';
			expiry = result.expiresAt ?? 0;
			copied = false;
			if (command.action === 'join') submitted = result.pending ? command.ticket : '';
			if (result.worksiteId) await host.activate(result.worksiteId);
			if (command.action === 'link' || command.action === 'unlink') await load();
			if (command.action === 'disable') mode = 'off';
		} catch (e) {
			error = guidance(e);
		} finally {
			try {
				await host.reload();
			} finally {
				busy = false;
			}
		}
	}
	return {
		load,
		joinPrompt,
		get proof() {
			return proof;
		},
		run,
		start() {
			void load();
			const timer = setInterval(() => (now = Date.now()), 1000);
			return () => clearInterval(timer);
		},
		async copy() {
			try {
				await copyText(ticket);
				copied = true;
			} catch {
				error = m.sync_error();
			}
		},
		remaining(end: number) {
			const left = Math.ceil(end - now / 1000);
			if (left <= 0) return m.sync_expired();
			const time = [Math.floor(left / 3600), Math.floor(left / 60) % 60, left % 60]
				.map((v) => String(v).padStart(2, '0'))
				.join(':');
			return m.sync_expires({ time });
		},
		get account() {
			return account;
		},
		get busy() {
			return busy;
		},
		get error() {
			return error;
		},
		get copied() {
			return copied;
		},
		get ticket() {
			return ticket;
		},
		get expiry() {
			return expiry;
		},
		get submitted() {
			return submitted;
		},
		get mode() {
			return mode;
		},
		set mode(value: SyncMode) {
			mode = value;
		}
	};
}
