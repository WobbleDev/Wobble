<script lang="ts">
	import SafetyNumber from '#lib/shared/sync/safety-number.svelte';
	import Check from '@lucide/svelte/icons/check';
	import Copy from '@lucide/svelte/icons/copy';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import { page } from '$app/state';
	import { getContext, onMount } from 'svelte';
	import { invalidateAll } from '$app/navigation';
	import { resolve } from '$app/paths';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { syncAction, syncAccount } from '#lib/client/sync-api.ts';
	import { setActiveWorksite } from '#lib/client/worksite-api.ts';
	import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SectionCard from '#lib/shared/ui/section-card.svelte';
	import { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import JoinWorksiteDialog from '#lib/shared/sync/join-worksite-dialog.svelte';
	import {
		activeSyncReadout,
		peerActivityLabel,
		relativeTimestamp,
		syncDotClass,
		syncDotTone
	} from '#lib/shared/sync/status-summary.ts';
	import { copyText } from '#lib/shared/text/clipboard.ts';
	import { createConfigurationSyncState } from './configuration-sync-state.svelte.ts';
	import { qrSvg } from './qr-svg.ts';

	let { worksite }: { worksite: Worksite } = $props();
	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const status = $derived(sync.status);
	let evidence = $state('');
	let adoption = $state<{ branch: string; review: string }>();
	const form = createSyncControls({
		account: syncAccount,
		action: syncAction,
		reload: sync.load,
		activate: async (id) => {
			await setActiveWorksite(id);
			await invalidateAll();
		}
	});
	const account = $derived(sync.account ?? form.account);
	const ui = createConfigurationSyncState({
		status: () => status,
		account: () => account,
		form,
		copyText
	});
	onMount(form.start);
	onMount(ui.start);

	const choices = $derived([
		{ mode: 'off' as const, title: m.sync_local(), body: m.sync_local_body() },
		{
			mode: 'always_available_dropbox' as const,
			title: m.sync_dropbox(),
			body: m.sync_dropbox_body()
		},
		{ mode: 'direct_arti' as const, title: m.sync_direct(), body: m.sync_direct_body() }
	]);
	const active = $derived(
		status !== undefined && status.mode !== 'off' && status.lifecycleState === 'active'
	);
	const dropboxDisabled = $derived(account?.configured === false);
	const linkedAccount = $derived(account?.email ?? account?.accountId ?? null);
	const requestInvites = $derived(
		status?.invites.filter((invite) => invite.requester !== null) ?? []
	);
	const openInvites = $derived(status?.invites.filter((invite) => invite.requester === null) ?? []);
	const tone = $derived(sync.failed ? 'warning' : syncDotTone(status));
	const toneClass = $derived(syncDotClass(tone));
	const qrMarkup = $derived(
		form.ticket ? qrSvg(form.ticket, { label: m.sync_qr_aria(), border: 4 }) : ''
	);
</script>

{#snippet modeSelector()}
	<div class="grid gap-1">
		<Field.FieldSet>
			<Field.FieldLegend class="sr-only">{m.sync_modes_heading()}</Field.FieldLegend>
			<div class="grid w-full grid-cols-1 gap-3 sm:grid-cols-3">
				{#each choices as choice (choice.mode)}
					<label
						class="group/cell relative flex min-h-tap min-w-0 cursor-pointer flex-col items-start gap-1 rounded-control border border-rule-strong bg-panel px-4 py-3 text-left transition-colors duration-(--motion-fast) hover:not-has-disabled:bg-hover has-checked:border-action has-checked:bg-inset has-checked:text-ink has-checked:hover:bg-inset has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-ring has-focus-visible:outline-solid has-disabled:cursor-not-allowed has-disabled:opacity-60"
					>
						<input
							type="radio"
							name="sync-mode-{worksite.id}"
							class="absolute inset-0 z-10 h-full w-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
							value={choice.mode}
							bind:group={form.mode}
							disabled={form.busy ||
								(choice.mode === 'always_available_dropbox' && dropboxDisabled)}
						/>
						<span class="flex w-full items-start justify-between gap-1 text-sm font-medium">
							{choice.title}
							<Check
								aria-hidden="true"
								class="mt-0.5 size-4 shrink-0 opacity-0 group-has-checked/cell:opacity-100"
							/>
						</span>
						<span class="text-sm text-ink-3 group-has-checked/cell:text-ink">
							{choice.mode === 'always_available_dropbox' && dropboxDisabled
								? m.sync_unconfigured()
								: choice.body}
						</span>
					</label>
				{/each}
			</div>
		</Field.FieldSet>
	</div>
{/snippet}

{#snippet consent()}
	{@const dropbox = form.mode === 'always_available_dropbox'}
	<div
		class="grid gap-3 rounded-control border border-rule bg-inset p-4 md:grid-cols-[minmax(0,1fr)_auto] md:items-center"
		data-sync-consent
	>
		<p class="min-w-0 text-sm wrap-anywhere text-ink-2">
			{#if !dropbox}
				{m.sync_consent_direct()}
			{:else if account?.accountId}
				{m.sync_consent_dropbox_linked({ account: account.email ?? account.accountId })}
			{:else}
				{m.sync_consent_dropbox()}
			{/if}
		</p>
		<Button
			class="h-auto min-h-9 py-2 whitespace-normal max-md:min-h-tap"
			disabled={form.busy || (dropbox && (dropboxDisabled || account === undefined))}
			onclick={() => void ui.enableSelected()}
		>
			{form.busy
				? m.sync_working()
				: !dropbox
					? m.sync_enable_direct()
					: account?.accountId
						? m.sync_enable_dropbox()
						: m.sync_link_and_enable()}
		</Button>
	</div>
{/snippet}

{#snippet deviceActivity(peer: SyncPeer)}
	{#if peer.thisComputer}
		{#if status?.confirmedAt !== null && status?.confirmedAt !== undefined}
			<span class="text-xs text-ink-3" data-peer-activity
				>{m.sync_last_synced({ time: relativeTimestamp(status.confirmedAt, ui.now) })}</span
			>
		{/if}
	{:else}
		<span class="text-xs text-ink-3" data-peer-activity>{peerActivityLabel(peer, ui.now)}</span>
	{/if}
{/snippet}

{#snippet syncHeading()}
	<span id="sync-title" class="section-title">{m.sync_title()}</span>
	<span
		class="inline-flex items-center gap-2 rounded-control bg-inset px-2.5 py-1 text-sm font-medium"
		class:text-state-error={tone === 'error'}
		class:text-ink-2={tone === 'neutral'}
		role="status"
	>
		<span class="size-2 shrink-0 rounded-full {toneClass}" aria-hidden="true" data-sync-dot={tone}
		></span>

		<span data-sync-status-label>{sync.label}</span></span
	>
{/snippet}

<SectionCard
	id="sync"
	data-testid="sync-well"
	aria-labelledby="sync-title"
	class="min-w-0 scroll-mt-6 {status && status.mode !== 'off' ? '' : 'py-3'}"
>
	{#if !status}
		<h2 class="flex min-h-8 items-center gap-2" aria-busy={!sync.failed}>
			{@render syncHeading()}
		</h2>
	{:else if status.mode === 'off'}
		<details class="group/sync min-w-0" data-section-disclosure open={page.url.hash === '#sync'}>
			<summary
				class="-mx-2 cursor-pointer list-none rounded-control px-2 hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid max-md:min-h-tap coarse:min-h-tap [&::-webkit-details-marker]:hidden"
			>
				<h2 class="flex min-h-8 items-center gap-2 max-md:min-h-tap coarse:min-h-tap">
					<span class="flex size-6 shrink-0 items-center justify-center" aria-hidden="true">
						<ChevronDown
							class="size-4 -rotate-90 text-ink-3 transition-transform duration-(--motion-base) ease-out group-open/sync:rotate-0 motion-reduce:transition-none"
						/>
					</span>
					{@render syncHeading()}
				</h2>
			</summary>
			<div class="sync-options grid gap-4 pt-2 pb-1">
				<p class="max-w-prose text-sm text-ink-3">{m.sync_privacy()}</p>
				{@render modeSelector()}
				{#if form.mode !== 'off'}{@render consent()}{/if}
				<div>
					<Button
						variant="outline"
						class="h-auto min-h-9 max-w-full py-2 whitespace-normal max-md:min-h-tap"
						onclick={ui.openJoin}>{m.sync_join_coworker()}</Button
					>
				</div>
			</div>
		</details>
	{:else}
		<header class="grid gap-2">
			<div class="flex flex-wrap items-center gap-3">
				<h2 class="flex flex-wrap items-center gap-3">{@render syncHeading()}</h2>
				{#if active && status}
					<Badge variant="secondary" class="font-mono" data-sync-epoch
						>{m.sync_epoch({ epoch: status.epoch })}</Badge
					>
				{/if}
			</div>
			{#if active && status}
				<div class="flex flex-wrap items-center justify-between gap-3">
					<p class="text-sm text-ink-3" data-sync-readout>
						{status.mode === 'always_available_dropbox' ? m.sync_dropbox() : m.sync_direct()} ·
						{activeSyncReadout(status, ui.now)}
					</p>
					<div class="flex flex-wrap items-center gap-2">
						<Button disabled={form.busy} onclick={ui.openInvite}>{m.sync_invite_coworker()}</Button>
						<Button variant="outline" disabled={form.busy} onclick={() => (ui.turnOffOpen = true)}
							>{m.sync_turn_off()}</Button
						>
					</div>
				</div>
			{:else if status?.lifecycleState === 'needs_relink'}
				<p class="text-sm font-medium text-[var(--state-warning)]" role="status">
					{m.sync_relink()}
				</p>
			{:else if status?.lifecycleState === 'disconnected_after_restore'}
				<p class="text-sm font-medium text-ink-2" role="status">{m.sync_restored()}</p>
			{:else if status?.lifecycleState === 'peer_conflict_halted'}
				<p class="rounded-control bg-inset p-3 text-sm font-semibold text-state-error" role="alert">
					{m.sync_conflict()}
				</p>
			{:else if status?.lifecycleState === 'revoked'}
				<p class="text-sm font-medium text-ink-2" role="status">{m.sync_revoked()}</p>
			{/if}
		</header>
	{/if}

	{#if status?.mode === 'direct_arti' && status.revokedPeers.length && (active || status.lifecycleState === 'peer_conflict_halted')}
		<div class="grid gap-2">
			<p class="text-sm">{m.sync_proof_help()}</p>
			<Button
				variant="outline"
				disabled={form.busy}
				onclick={() => void form.run({ action: 'exportEvidence' })}>{m.sync_proof()}</Button
			>
			{#if form.proof}<Input
					readonly
					aria-label={m.sync_proof()}
					value={form.proof}
					onclick={(event) => event.currentTarget.select()}
				/>{/if}
			{#if active}
				<Input
					aria-label={m.sync_compare()}
					bind:value={evidence}
					autocomplete="off"
					spellcheck={false}
				/>
				<Button
					disabled={form.busy || !evidence.trim()}
					onclick={() => void form.run({ action: 'checkEvidence', proof: evidence.trim() })}
					>{m.sync_compare()}</Button
				>
			{/if}
		</div>
	{/if}
	{#if status?.lifecycleState === 'needs_relink'}
		<div class="flex flex-wrap items-center gap-2">
			<Button disabled={form.busy} onclick={() => void form.run({ action: 'link' })}>
				{form.busy ? m.sync_working() : m.sync_link()}
			</Button>
			<Button variant="outline" disabled={form.busy} onclick={() => (ui.turnOffOpen = true)}>
				{m.sync_turn_off()}
			</Button>
		</div>
	{:else if status?.lifecycleState === 'disconnected_after_restore'}
		<div class="grid gap-3 md:grid-cols-3">
			<div class="grid content-start gap-2 rounded-control border border-rule p-4">
				<h3 class="text-sm font-medium">{m.sync_keep()}</h3>
				<p class="text-sm text-ink-3">{m.sync_local_body()}</p>
				<Button
					variant="outline"
					disabled={form.busy}
					onclick={() => void form.run({ action: 'localOnly' })}>{m.sync_keep()}</Button
				>
			</div>
			<div class="grid content-start gap-2 rounded-control border border-rule p-4">
				<h3 class="text-sm font-medium">{m.sync_reconnect()}</h3>
				<p class="text-sm text-ink-3">{m.sync_reconnect_body()}</p>
				<Button variant="outline" disabled={form.busy} onclick={ui.openReconnect}
					>{m.sync_reconnect()}</Button
				>
			</div>
			<div class="grid content-start gap-2 rounded-control border border-rule p-4">
				<h3 class="text-sm font-medium">{m.sync_start()}</h3>
				<p class="text-sm text-ink-3">{m.sync_start_body()}</p>
				<Button
					variant="outline"
					disabled={form.busy}
					aria-expanded={ui.restoredChoice === 'new'}
					onclick={() => (ui.restoredChoice = 'new')}>{m.sync_start()}</Button
				>
			</div>
		</div>
		{#if ui.restoredChoice === 'new'}
			<div class="grid gap-3 rounded-control border border-rule bg-inset p-4">
				{@render modeSelector()}
				{#if form.mode !== 'off'}{@render consent()}{/if}
			</div>
		{/if}
	{:else if status?.lifecycleState === 'peer_conflict_halted'}
		<p class="text-sm text-ink-3">{m.sync_branch_body()}</p>
		<p class="rounded-control border border-rule bg-inset p-3 font-medium tabular-nums">
			{m.sync_queue({ count: status.queued })}
		</p>
		<strong>{m.sync_devices()}</strong>
		{#each status.peers as peer (peer.deviceId)}<p>
				{peer.deviceName} <code class="break-all">{peer.deviceId}</code>
			</p>{/each}
		<div class="grid gap-3 md:grid-cols-2">
			{#each status.conflictBranches as branch, index (branch.branchId)}
				{@const letter = String.fromCharCode(65 + index)}
				{@const label = m.sync_branch_name({ letter })}
				<div
					class="grid content-start gap-2 rounded-control border border-rule p-4"
					data-conflict-branch
				>
					<div class="flex flex-wrap items-center justify-between gap-2">
						<h3 class="text-sm font-semibold">{label}</h3>
						<SafetyNumber value={branch.safetyNumber} />
					</div>
					<p class="text-sm text-ink-2">
						{m.sync_branch_revoked({
							signer: branch.signerDeviceName,
							revoked: branch.revokedDeviceNames.join(', ')
						})}
					</p>
					{#if branch.canAdopt && status.review}
						<Button
							disabled={form.busy}
							onclick={() => {
								if (status?.review) adoption = { branch: branch.branchId, review: status.review };
							}}>{m.sync_keep_branch({ label })}</Button
						>
					{/if}
				</div>
			{/each}
		</div>
		<div>
			<Button
				variant="outline"
				disabled={form.busy}
				onclick={() => void form.run({ action: 'localOnly' })}>{m.sync_private()}</Button
			>
		</div>
	{:else if status?.lifecycleState === 'revoked'}
		<div>
			<Button disabled={form.busy} onclick={() => void ui.acknowledge()}>{m.sync_ack()}</Button>
		</div>
	{:else if active && status?.needsSetup}
		<Button
			disabled={form.busy}
			onclick={() => void form.run({ action: 'enable', mode: 'always_available_dropbox' })}
			>{m.sync_setup()}</Button
		>
		<Button variant="outline" disabled={form.busy} onclick={() => (ui.turnOffOpen = true)}
			>{m.sync_turn_off()}</Button
		>
	{:else if active && status}
		{#if requestInvites.length > 0}
			<div class="grid gap-2">
				<h3 class="text-sm font-semibold">{m.sync_pending_requests()}</h3>
				<ul class="grid gap-3 lg:grid-cols-2">
					{#each requestInvites as invite (invite.inviteId)}
						<li
							class="grid content-start gap-3 rounded-control border border-s-2 border-rule border-s-ink bg-inset p-4"
							data-request-row={invite.inviteId}
						>
							<strong class="text-sm break-words"
								>{invite.requesterName ?? invite.requester ?? m.sync_requester_fallback()}</strong
							>
							{#if invite.safetyNumber}
								<div class="grid gap-1">
									<span class="key">{m.sync_safety_number()}</span>
									<SafetyNumber value={invite.safetyNumber} />
									<p class="text-xs text-ink-3">{m.sync_safety_hint()}</p>
								</div>
							{/if}
							<div class="flex flex-wrap items-center gap-2">
								<Button
									size="sm"
									disabled={form.busy}
									onclick={() => void form.run({ action: 'approve', inviteId: invite.inviteId })}
									>{m.sync_approve()}</Button
								>
								<Button
									size="sm"
									variant="outline"
									disabled={form.busy}
									onclick={() => void form.run({ action: 'decline', inviteId: invite.inviteId })}
									>{m.sync_decline()}</Button
								>
							</div>
						</li>
					{/each}
				</ul>
			</div>
		{/if}
		<div class="grid gap-6 lg:grid-cols-2">
			<div class="grid content-start gap-3">
				<div class="flex flex-wrap items-baseline justify-between gap-2">
					<h3 class="text-sm font-semibold">{m.sync_devices()}</h3>
					<span class="text-xs text-ink-3"
						>{m.sync_devices_count({ count: status.peers.length })}</span
					>
				</div>
				<p class="text-sm text-ink-3">{m.sync_equal()}</p>
				<ul class="grid gap-2">
					{#each status.peers as peer (peer.deviceId)}
						<li
							class="grid gap-2 rounded-control border border-rule p-3"
							data-device-row={peer.deviceId}
						>
							<div class="flex flex-wrap items-center gap-2">
								{#if ui.renameOpen && peer.thisComputer}
									<div class="flex min-w-0 flex-1 flex-wrap items-center gap-2">
										<Input
											aria-label={m.sync_rename_label()}
											value={ui.renameValue}
											oninput={(event) => (ui.renameValue = event.currentTarget.value)}
											maxlength={64}
											class="min-w-0 flex-1"
										/>
										<Button size="sm" disabled={form.busy} onclick={() => void ui.saveRename()}
											>{m.sync_rename_save()}</Button
										>
										<Button
											size="sm"
											variant="outline"
											disabled={form.busy}
											onclick={() => (ui.renameOpen = false)}>{m.sync_rename_cancel()}</Button
										>
									</div>
								{:else}
									<strong class="min-w-0 text-sm wrap-anywhere">{peer.deviceName}</strong>
									{#if peer.thisComputer}
										<Badge variant="secondary">{m.sync_this()}</Badge>
										<Button
											size="sm"
											variant="ghost"
											disabled={form.busy}
											class="ms-auto"
											aria-label={m.sync_rename()}
											onclick={ui.startRename}>{m.sync_rename()}</Button
										>
									{:else}
										<Button
											size="sm"
											variant="outline"
											class="ml-auto"
											disabled={form.busy}
											onclick={() => ui.openRevoke(peer)}>{m.sync_revoke()}</Button
										>
									{/if}
								{/if}
							</div>
							{#if ui.renameOpen && peer.thisComputer && ui.renameError}
								<p class="text-sm text-state-error" role="alert">{ui.renameError}</p>
							{/if}
							<div class="flex flex-wrap items-center gap-2">
								{@render deviceActivity(peer)}
							</div>
						</li>
					{/each}
				</ul>
				{#if status.revokedPeers.length > 0}
					<div class="grid gap-1">
						<h4 class="key">{m.sync_revoked_heading()}</h4>
						<ul class="grid gap-1 text-sm text-ink-3">
							{#each status.revokedPeers as peer (peer.deviceId)}
								<li class="break-words" data-revoked-peer={peer.deviceId}>{peer.deviceName}</li>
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
									<span class="text-sm break-all text-ink-2"
										>{invite.target ?? m.sync_invitation_open()}</span
									>
									<span class="text-xs text-ink-3">{form.remaining(invite.expiresAt)}</span>
									<div class="flex flex-wrap items-center gap-2">
										{#if invite.ticket}
											<Button
												size="sm"
												variant="outline"
												onclick={() => void ui.copyInvite(invite.inviteId, invite.ticket)}
											>
												<span
													class="inline-grid size-4 shrink-0 place-items-center"
													aria-hidden="true"
												>
													{#if ui.copiedInviteId === invite.inviteId}
														<Check class="size-4 text-state-success" />
													{:else}
														<Copy class="size-4" />
													{/if}
												</span>
												<span>{m.sync_copy()}</span>
												<span class="sr-only" role="status" aria-live="polite"
													>{ui.copiedInviteId === invite.inviteId ? m.sync_copied() : ''}</span
												>
											</Button>
										{/if}
										<Button
											size="sm"
											variant="outline"
											disabled={form.busy}
											onclick={() => void form.run({ action: 'cancel', inviteId: invite.inviteId })}
											>{m.sync_cancel()}</Button
										>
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
		<div
			class="flex flex-wrap items-center justify-between gap-3 border-t border-rule pt-4 text-sm"
		>
			<div class="flex flex-wrap items-center gap-2 text-ink-3">
				{#if status.mode === 'always_available_dropbox'}
					<span>{linkedAccount ? m.sync_account() + ': ' + linkedAccount : m.sync_account()}</span>
					<a class="underline" href={resolve('/settings#privacy')}>{m.sync_manage_settings()}</a>
				{:else}
					<span>{m.sync_direct_body()}</span>
				{/if}
			</div>
			<Button variant="outline" size="sm" onclick={ui.openJoin}>{m.sync_join_another()}</Button>
		</div>
	{/if}

	{#if form.busy}
		<p role="status" class="sync-activity text-sm text-ink-3">{m.sync_working()}</p>
	{/if}
	{#if form.error}
		<p role="alert" class="text-sm text-state-error">{form.error}</p>
	{/if}
	{#if sync.failed}
		<div class="flex flex-wrap items-center gap-3">
			<p role="alert" class="text-sm text-state-error">{m.sync_error()}</p>
			<Button variant="outline" onclick={() => void sync.load()}>{m.common_retry()}</Button>
		</div>
	{/if}
</SectionCard>

<Dialog.Root bind:open={ui.inviteOpen}>
	<Dialog.Content class="max-h-[85vh] overflow-y-auto sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>{m.sync_invite_dialog_title()}</Dialog.Title>
			<Dialog.Description>
				{status?.mode === 'direct_arti' ? m.sync_direct_both_open() : m.sync_privacy()}
			</Dialog.Description>
		</Dialog.Header>
		<div class="grid gap-4">
			{#if !form.ticket}
				{#if status?.mode === 'always_available_dropbox'}
					<div class="grid gap-2">
						<label class="field-label" for="sync-invite-target">{m.sync_email()}</label>
						<Input
							id="sync-invite-target"
							type="email"
							placeholder={m.sync_email()}
							bind:value={ui.inviteTarget}
							disabled={form.busy}
						/>
						<p class="text-xs text-ink-3">{m.sync_email_hint()}</p>
					</div>
					<Button
						disabled={form.busy || !ui.inviteTarget.trim()}
						onclick={() => void ui.createInvite()}
						>{form.busy ? m.sync_working() : m.sync_create()}</Button
					>
				{:else}
					<p class="text-sm text-ink-2">{m.sync_direct_both_open()}</p>
					<Button disabled={form.busy} onclick={() => void ui.createInvite()}
						>{form.busy ? m.sync_working() : m.sync_create()}</Button
					>
				{/if}
			{:else}
				{#if qrMarkup}
					<div
						class="mx-auto aspect-square w-64 max-w-full rounded-control border border-rule bg-white p-3 [&_svg]:h-auto [&_svg]:w-full"
						data-invite-qr
					>
						<!-- eslint-disable-next-line svelte/no-at-html-tags -- trusted SVG generated from the invite ticket -->
						{@html qrMarkup}
					</div>
				{/if}
				<p class="text-center text-sm font-medium text-ink-2 tabular-nums">
					{form.remaining(form.expiry)}
				</p>
				<div class="flex items-center gap-2">
					<Input
						class="min-w-0 flex-1 font-mono text-xs"
						readonly
						value={form.ticket}
						aria-label={m.sync_code()}
						onclick={(event) => event.currentTarget.select()}
					/>
					<Button class="min-w-24" variant="outline" onclick={() => void form.copy()}>
						<span class="inline-grid size-4 shrink-0 place-items-center" aria-hidden="true">
							{#if form.copied}
								<Check class="size-4 text-state-success" />
							{:else}
								<Copy class="size-4" />
							{/if}
						</span>
						<span>{m.sync_copy()}</span>
						<span class="sr-only" role="status" aria-live="polite"
							>{form.copied ? m.sync_copied() : ''}</span
						>
					</Button>
				</div>
				{#if status?.mode === 'direct_arti'}
					<p class="text-sm text-ink-3">{m.sync_direct_both_open()}</p>
				{/if}
			{/if}
			{#if form.error}
				<p class="text-sm text-state-error" role="alert">{form.error}</p>
			{/if}
		</div>
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root
	open={!!adoption}
	onOpenChange={(open) => {
		if (!open) adoption = undefined;
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.sync_branch()}</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_resume_confirm()}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				disabled={!adoption || adoption.review !== status?.review || form.busy}
				onclick={() => {
					if (adoption) void form.run({ action: 'adopt', ...adoption });
				}}>{m.sync_branch()}</AlertDialog.Action
			>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
<AlertDialog.Root bind:open={ui.turnOffOpen}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.sync_turn_off()}</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_turn_off_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				onclick={() => {
					ui.turnOffOpen = false;
					void form.run({ action: 'disable' });
				}}>{m.sync_turn_off()}</AlertDialog.Action
			>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
	open={ui.revoking !== null}
	onOpenChange={(open) => {
		if (!open) ui.closeRevoke();
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title
				>{m.sync_revoke_title({ name: ui.revoking?.deviceName ?? '' })}</AlertDialog.Title
			>
			<AlertDialog.Description>{m.sync_revoke_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if ui.revoking}
			<div class="grid gap-2">
				<Field.FieldLabel for="sync-revoke-confirm" class="field-label">
					{m.sync_revoke_type({ name: ui.revoking.deviceName })}
				</Field.FieldLabel>
				<Input
					id="sync-revoke-confirm"
					bind:value={ui.revokeTyped}
					autocomplete="off"
					spellcheck={false}
				/>
			</div>
		{/if}
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				variant="destructive"
				class="bg-destructive text-on-action hover:bg-destructive/90"
				disabled={!ui.revokeArmed || form.busy}
				onclick={() => void ui.confirmRevoke()}>{m.sync_revoke()}</AlertDialog.Action
			>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<JoinWorksiteDialog bind:open={ui.joinOpen} replace={ui.joinReplace} />

<style>
	.sync-options,
	.sync-activity {
		animation: sync-enter var(--motion-base) var(--ease-out);
	}
	@keyframes sync-enter {
		from {
			opacity: 0.45;
			translate: 0 -3px;
		}
	}
</style>
