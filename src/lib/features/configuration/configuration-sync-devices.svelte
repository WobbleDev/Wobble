<script lang="ts">
	import CopyLabel from '#lib/shared/ui/copy-label.svelte';
	import type { SyncInvitation } from '#lib/client/generated/SyncInvitation.ts';
	import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
	import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import {
		peerActivityLabel,
		peerDeliveryLabel,
		peerMembershipLabel,
		peerVerificationLabel,
		relativeTimestamp
	} from '#lib/shared/sync/status-summary.ts';
	import type { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import type { createConfigurationSyncState } from './configuration-sync-state.svelte.ts';

	let {
		status,
		form,
		ui,
		requestInvites
	}: {
		status: SyncStatus;
		form: ReturnType<typeof createSyncControls>;
		ui: ReturnType<typeof createConfigurationSyncState>;
		requestInvites: SyncInvitation[];
	} = $props();

	const openInvites = $derived(status?.invites.filter((invite) => invite.requester === null) ?? []);
</script>

{#snippet deviceActivity(peer: SyncPeer)}
	{#if peer.thisComputer}
		{#if status?.confirmedAt !== null && status?.confirmedAt !== undefined}
			<span class="text-xs text-ink-3" data-peer-activity>
				{m.sync_last_synced({ time: relativeTimestamp(status.confirmedAt, ui.now) })}
			</span>
		{/if}
	{:else}
		<span class="text-xs text-ink-3" data-peer-activity>{peerActivityLabel(peer, ui.now)}</span>
	{/if}
{/snippet}

<div class="grid gap-6 lg:grid-cols-2">
	<div class="grid content-start gap-3">
		<div class="flex flex-wrap items-baseline justify-between gap-2">
			<h3 class="text-sm font-semibold">{m.sync_devices()}</h3>
			<span class="text-xs text-ink-3">{m.sync_devices_count({ count: status.peers.length })}</span>
		</div>
		<p class="text-sm text-ink-3">{m.sync_equal()}</p>
		<ul class="grid gap-2">
			{#each status.peers as peer (peer.deviceId)}
				<li
					class="grid gap-3 rounded-control border border-rule p-3 min-[42rem]:grid-cols-[minmax(0,1fr)_minmax(0,0.9fr)_minmax(0,0.7fr)_minmax(0,0.8fr)_auto] min-[42rem]:items-center"
					data-device-row={peer.deviceId}
				>
					<div class="flex min-w-0 flex-wrap items-center gap-2">
						{#if ui.renameOpen && peer.thisComputer}
							<div class="flex min-w-0 flex-1 flex-wrap items-center gap-2">
								<Input
									{@attach (node) => {
										node.focus();
										node.select();
									}}
									aria-label={m.sync_rename_label()}
									aria-invalid={Boolean(ui.renameError) || undefined}
									aria-describedby={ui.renameError ? 'sync-rename-error' : undefined}
									value={ui.renameValue}
									oninput={(event) => (ui.renameValue = event.currentTarget.value)}
									onkeydown={(event) => {
										if (event.key === 'Enter') {
											event.preventDefault();
											void ui.saveRename();
										} else if (event.key === 'Escape') {
											event.preventDefault();
											ui.renameOpen = false;
										}
									}}
									maxlength={64}
									class="min-w-0 flex-1"
								/>
								<Button
									size="sm"
									tapTarget="compact"
									disabled={form.busy}
									onclick={() => void ui.saveRename()}
								>
									{m.sync_rename_save()}
								</Button>
								<Button
									size="sm"
									variant="outline"
									tapTarget="compact"
									disabled={form.busy}
									onclick={() => (ui.renameOpen = false)}
								>
									{m.sync_rename_cancel()}
								</Button>
							</div>
						{:else}
							<strong class="min-w-0 text-sm wrap-anywhere">{peer.deviceName}</strong>
							{#if peer.thisComputer}
								<Badge variant="secondary">{m.sync_this()}</Badge>
							{/if}
						{/if}
					</div>
					<div class="grid min-w-0 gap-0.5 text-xs">
						<span class="text-ink-2">{peerMembershipLabel('member')}</span>
						<span class="text-ink-3" data-peer-verification>
							{m.sync_verification()}: {peerVerificationLabel({
								thisComputer: peer.thisComputer
							})}
						</span>
					</div>
					<div class="min-w-0 text-xs text-ink-2" data-peer-delivery>
						{peerDeliveryLabel(peer, status.confirmed)}
					</div>
					<div class="min-w-0">
						{@render deviceActivity(peer)}
					</div>
					{#if !(ui.renameOpen && peer.thisComputer)}
						<div class="flex shrink-0 items-center justify-end gap-2">
							{#if peer.thisComputer}
								<Button
									size="sm"
									variant="ghost"
									tapTarget="compact"
									disabled={form.busy}
									aria-label={m.sync_rename()}
									onclick={ui.startRename}
								>
									{m.sync_rename()}
								</Button>
							{:else}
								<Button
									size="sm"
									variant="outline"
									tapTarget="compact"
									disabled={form.busy}
									onclick={() => ui.openRevoke(peer)}
								>
									{m.sync_revoke()}
								</Button>
							{/if}
						</div>
					{/if}
					{#if ui.renameOpen && peer.thisComputer && ui.renameError}
						<p id="sync-rename-error" class="col-span-full text-sm text-state-error" role="alert">
							{ui.renameError}
						</p>
					{/if}
				</li>
			{/each}
		</ul>
		{#if status.revokedPeers.length > 0}
			<div class="grid gap-1">
				<h4 class="key">{m.sync_revoked_heading()}</h4>
				<ul class="grid gap-1 text-sm text-ink-3">
					{#each status.revokedPeers as peer (peer.deviceId)}
						<li
							class="flex flex-wrap items-center justify-between gap-2 break-words"
							data-revoked-peer={peer.deviceId}
						>
							<span>{peer.deviceName}</span>
							<Badge variant="secondary">{peerMembershipLabel('removed')}</Badge>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
	</div>

	<div class="grid content-start gap-3">
		<h3 class="text-sm font-semibold">{m.sync_invitations()}</h3>
		{#if openInvites.length > 0}
			<div class="grid gap-2">
				<h4 class="key">{m.sync_open_invites()}</h4>
				<ul class="grid gap-2">
					{#each openInvites as invite (invite.inviteId)}
						<li
							class="grid gap-2 rounded-control border border-rule p-3"
							data-open-invite={invite.inviteId}
						>
							<span class="text-sm break-all text-ink-2">
								{invite.target ?? m.sync_invitation_open()}
							</span>
							<span class="text-xs text-ink-3">{form.remaining(invite.expiresAt)}</span>
							<div class="flex flex-wrap items-center gap-2">
								{#if invite.ticket}
									<Button
										size="sm"
										variant="outline"
										tapTarget="compact"
										onclick={() => void ui.copyInvite(invite.inviteId, invite.ticket)}
									>
										<CopyLabel
											copied={ui.copiedInviteId === invite.inviteId}
											label={m.sync_copy()}
											copiedLabel={m.sync_copied()}
										/>
									</Button>
								{/if}
								<Button
									size="sm"
									variant="outline"
									tapTarget="compact"
									disabled={form.busy}
									onclick={() => void form.run({ action: 'cancel', inviteId: invite.inviteId })}
								>
									{m.sync_cancel()}
								</Button>
							</div>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
		{#if requestInvites.length === 0 && openInvites.length === 0}
			<p class="text-sm text-ink-3">{m.sync_no_invitations()}</p>
		{/if}
	</div>
</div>
