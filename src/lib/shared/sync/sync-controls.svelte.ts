import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
import type { SyncInvitePreview } from '#lib/client/generated/SyncInvitePreview.ts';
import type { SyncMode } from '#lib/client/generated/SyncMode.ts';
import type { SyncReply } from '#lib/client/generated/SyncReply.ts';
import { m } from '#lib/paraglide/messages.js';
import { copyText } from '#lib/shared/text/clipboard.ts';

const invitePattern = /^wobble-invite:\/\/(?:[0-9a-f]{2}){1,4096}$/;

function errorCode(error: unknown): string {
	return typeof error === 'object' &&
		error !== null &&
		'code' in error &&
		typeof (error as { code: unknown }).code === 'string'
		? (error as { code: string }).code
		: '';
}

function guidance(error: unknown, context: 'general' | 'rename' = 'general') {
	switch (errorCode(error)) {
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
		case 'sync_unsupported_schema_version':
			return m.sync_update_needed();
		case 'sync_invite_revoked':
			return m.sync_withdrawn();
		case 'sync_invalid_device_name':
			return context === 'rename' ? m.sync_rename_failed() : m.sync_error();
		default:
			return m.sync_error();
	}
}

export function createSyncControls(host: {
	account: () => Promise<SyncAccount>;
	action: (command: SyncCommand) => Promise<SyncReply>;
	reload: () => Promise<void>;
	activate: (id: string) => Promise<void>;
	onJoinAccepted?: (id: string) => void | Promise<void>;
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

	let account = $state.raw<SyncAccount>();
	let busy = $state(false);
	let error = $state('');
	let ticket = $state('');
	let proof = $state('');
	let submittedMode = $state<SyncMode>('off');
	let expiry = $state(0);
	let copied = $state(false);
	let submitted = $state('');
	let safetyNumber = $state('');
	let preview = $state<SyncInvitePreview | null>(null);
	let inspectedTicket = $state('');
	let inspectGeneration = 0;
	let joinGeneration = 0;
	let now = $state(readNow());
	let mode = $state<SyncMode>('off');
	async function load() {
		try {
			account = await host.account();
		} catch (e) {
			error = guidance(e);
		}
	}
	async function refresh() {
		try {
			await host.reload();
		} finally {
			await load();
		}
	}
	async function applyJoinResult(result: SyncReply, ticketValue: string, generation: number) {
		if (generation !== joinGeneration) return;
		if (result.pending) {
			submitted = ticketValue;
			safetyNumber = result.safetyNumber ?? '';
			return;
		}
		submitted = '';
		safetyNumber = '';
		preview = null;
		inspectedTicket = '';
		if (result.worksiteId) {
			if (generation !== joinGeneration) return;
			if (host.onJoinAccepted) {
				await host.onJoinAccepted(result.worksiteId);
			} else {
				await host.activate(result.worksiteId);
			}
		}
	}
	async function withBusy(
		work: () => Promise<void>,
		context: 'general' | 'rename' = 'general',
		isStale: () => boolean = () => false
	): Promise<boolean> {
		if (busy) return false;
		busy = true;
		error = '';
		let ok = false;
		try {
			await work();
			ok = !isStale();
		} catch (e) {
			if (!isStale()) error = guidance(e, context);
		} finally {
			try {
				if (!isStale()) await refresh();
			} finally {
				busy = false;
			}
		}
		return ok;
	}
	async function run(command: SyncCommand) {
		if (busy) return;
		if (command.action === 'join' && !invitePattern.test(command.ticket)) {
			error = m.sync_invalid();
			return;
		}
		const generation = command.action === 'join' ? ++joinGeneration : joinGeneration;
		const isStale = () => command.action === 'join' && generation !== joinGeneration;
		await withBusy(
			async () => {
				const result = await host.action(command);
				if (command.action === 'exportEvidence') proof = result.ticket ?? '';
				if (command.action === 'invite') {
					ticket = result.ticket ?? '';
					expiry = result.expiresAt ?? 0;
					copied = false;
				}
				if (command.action === 'join') {
					if (isStale()) return;
					submittedMode = command.consent;
					await applyJoinResult(result, command.ticket, generation);
				} else if (result.worksiteId) {
					await host.activate(result.worksiteId);
				}
				if (command.action === 'disable') mode = 'off';
			},
			'general',
			isStale
		);
	}
	async function inspect(raw: string) {
		const value = raw.trim();
		const generation = ++inspectGeneration;
		if (!invitePattern.test(value)) {
			preview = null;
			inspectedTicket = '';
			return;
		}
		try {
			const result = await host.action({ action: 'inspect', ticket: value });
			if (generation !== inspectGeneration) return;
			preview = result.preview;
			inspectedTicket = value;
		} catch (e) {
			if (generation !== inspectGeneration) return;
			preview = null;
			inspectedTicket = value;
			error = guidance(e);
		}
	}
	/** Links Dropbox when needed, then enables Always-Available Sync. Stops if OAuth fails. */
	async function linkAndEnable() {
		await withBusy(async () => {
			await host.action({ action: 'link' });
			await host.action({ action: 'enable', mode: 'always_available_dropbox' });
			mode = 'always_available_dropbox';
		});
	}
	/** Links Dropbox when needed, then submits the join request. */
	async function linkAndJoin(rawTicket: string, replace: boolean) {
		const value = rawTicket.trim();
		if (busy) return;
		if (!invitePattern.test(value)) {
			error = m.sync_invalid();
			return;
		}
		const generation = ++joinGeneration;
		const isStale = () => generation !== joinGeneration;
		await withBusy(
			async () => {
				await host.action({ action: 'link' });
				if (isStale()) return;
				submittedMode = 'always_available_dropbox';
				const result = await host.action({
					action: 'join',
					ticket: value,
					replace,
					consent: submittedMode
				});
				if (isStale()) return;
				await applyJoinResult(result, value, generation);
			},
			'general',
			isStale
		);
	}
	async function renameDevice(name: string): Promise<boolean> {
		return withBusy(async () => {
			await host.action({ action: 'renameDevice', name });
		}, 'rename');
	}
	return {
		load,
		refresh,
		run,
		inspect,
		linkAndEnable,
		linkAndJoin,
		renameDevice,
		start() {
			void load();
			return subscribeTick(() => {
				now = readNow();
			});
		},
		clearInvite() {
			ticket = '';
			expiry = 0;
			copied = false;
		},
		clearJoinState() {
			inspectGeneration += 1;
			joinGeneration += 1;
			submitted = '';
			submittedMode = 'off';
			safetyNumber = '';
			preview = null;
			inspectedTicket = '';
			error = '';
		},
		async copy(value?: string) {
			const text = value ?? ticket;
			if (!text) return;
			try {
				await copyText(text);
				copied = true;
			} catch {
				error = m.sync_copy_failed();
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
		set error(value: string) {
			error = value;
		},
		get copied() {
			return copied;
		},
		get proof() {
			return proof;
		},
		get submittedMode() {
			return submittedMode;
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
		get safetyNumber() {
			return safetyNumber;
		},
		get preview() {
			return preview;
		},
		get inspectedTicket() {
			return inspectedTicket;
		},
		get mode() {
			return mode;
		},
		set mode(value: SyncMode) {
			mode = value;
		}
	};
}
