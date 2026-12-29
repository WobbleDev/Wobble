<script lang="ts">
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import { page } from '$app/state';
	import { getContext, onMount, tick } from 'svelte';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';
	import { resolve } from '$app/paths';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { core } from '#lib/client/generated/core.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SectionCard from '#lib/shared/ui/section-card.svelte';
	import { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import {
		joinDialogHostKey,
		type JoinDialogHost
	} from '#lib/shared/sync/join-dialog-host.svelte.ts';
	import { activeSyncReadout, syncDotClass, syncDotTone } from '#lib/shared/sync/status-summary.ts';
	import { copyText } from '#lib/shared/text/clipboard.ts';
	import ConfigurationSyncDecisions from './configuration-sync-decisions.svelte';
	import ConfigurationSyncDevices from './configuration-sync-devices.svelte';
	import ConfigurationSyncDialogs from './configuration-sync-dialogs.svelte';
	import ConfigurationSyncSetup from './configuration-sync-setup.svelte';
	import { createConfigurationSyncState } from './configuration-sync-state.svelte.ts';
	import { syncCollapsedHeadingSummary } from './sync-decisions.ts';

	let { worksite }: { worksite: Worksite } = $props();
	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const joinHost = getContext<JoinDialogHost>(joinDialogHostKey);
	const status = $derived(sync.status);
	let syncSectionEl = $state<HTMLElement | null>(null);
	const activeWorksite = getActiveWorksite();
	const form = createSyncControls({
		account: () => core.syncAccount(null),
		action: (command) => core.sync(command),
		reload: sync.load,
		activate: (id) => activeWorksite.open(id)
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

	const active = $derived(
		status !== undefined && status.mode !== 'off' && status.lifecycleState === 'active'
	);
	const linkedAccount = $derived(account?.email ?? account?.accountId ?? null);
	const requestInvites = $derived(
		status?.invites.filter((invite) => invite.requester !== null) ?? []
	);
	const collapsedDecisionSummary = $derived(syncCollapsedHeadingSummary(status));
	async function focusNextDecision() {
		await tick();
		const next = syncSectionEl?.querySelector<HTMLElement>('[data-sync-decision-action]');
		if (next) {
			next.focus();
			return;
		}
		syncSectionEl?.querySelector<HTMLElement>('#sync-title')?.focus();
	}
	const tone = $derived(sync.failed ? 'warning' : syncDotTone(status));
	const toneClass = $derived(syncDotClass(tone));
</script>

{#snippet syncHeading()}
	<span id="sync-title" tabindex="-1" class="section-title min-w-0 break-words">
		{m.sync_title()}
	</span>
	<span
		class="inline-flex max-w-full min-w-0 items-center gap-2 rounded-control bg-inset px-2.5 py-1 text-sm font-medium"
		class:text-state-error={tone === 'error'}
		class:text-ink-2={tone === 'neutral'}
		role="status"
	>
		<span class="size-2 shrink-0 rounded-full {toneClass}" aria-hidden="true" data-sync-dot={tone}
		></span>

		<span data-sync-status-label class="min-w-0 break-words">{sync.label}</span>
	</span>
	{#if collapsedDecisionSummary}
		<Badge
			variant="secondary"
			class="h-auto max-w-full whitespace-normal tabular-nums"
			data-sync-decision-summary
		>
			{collapsedDecisionSummary.title} · {collapsedDecisionSummary.count}
		</Badge>
	{/if}
{/snippet}

<div bind:this={syncSectionEl} class="contents">
	<SectionCard
		id="sync"
		data-testid="sync-well"
		aria-labelledby="sync-title"
		class="min-w-0 scroll-mt-6 {status && status.mode !== 'off' ? '' : 'py-3'}"
	>
		{#if !status}
			<h2 class="flex min-h-8 flex-wrap items-center gap-2" aria-busy={!sync.failed}>
				{@render syncHeading()}
			</h2>
		{:else if status.mode === 'off'}
			<details class="group/sync min-w-0" data-section-disclosure open={page.url.hash === '#sync'}>
				<summary
					class="-mx-2 cursor-pointer list-none rounded-control px-2 hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus focus-visible:outline-solid max-md:min-h-tap coarse:min-h-tap [&::-webkit-details-marker]:hidden"
				>
					<h2 class="flex min-h-8 flex-wrap items-center gap-2 max-md:min-h-tap coarse:min-h-tap">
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
					<ConfigurationSyncSetup {worksite} {account} {form} {ui} />
					<div>
						<Button
							variant="outline"
							class="h-auto min-h-9 max-w-full py-2 whitespace-normal max-md:min-h-tap"
							onclick={(event) => joinHost.request('join', event.currentTarget)}
						>
							{m.sync_join_coworker()}
						</Button>
					</div>
				</div>
			</details>
		{:else}
			<header class="grid gap-2">
				<div class="flex flex-wrap items-center gap-3">
					<h2 class="flex flex-wrap items-center gap-3">{@render syncHeading()}</h2>
					{#if active && status}
						<Badge variant="secondary" class="font-mono" data-sync-epoch>
							{m.sync_epoch({ epoch: status.epoch })}
						</Badge>
					{/if}
				</div>
				{#if active && status}
					<div class="flex flex-wrap items-center justify-between gap-3">
						<p class="text-sm text-ink-3" data-sync-readout>
							{status.mode === 'always_available_dropbox' ? m.sync_dropbox() : m.sync_direct()} ·
							{activeSyncReadout(status, ui.now)}
						</p>
						<div class="flex flex-wrap items-center gap-2">
							<Button
								class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
								disabled={form.busy}
								onclick={ui.openInvite}
							>
								{m.sync_invite_coworker()}
							</Button>
							<Button
								variant="outline"
								class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
								disabled={form.busy}
								onclick={() => (ui.turnOffOpen = true)}
							>
								{m.sync_turn_off()}
							</Button>
						</div>
					</div>
				{:else if status?.lifecycleState === 'needs_relink'}
					<p class="text-sm font-medium text-[var(--state-warning)]" role="status">
						{m.sync_relink()}
					</p>
				{:else if status?.lifecycleState === 'disconnected_after_restore'}
					<p class="text-sm font-medium text-ink-2" role="status">{m.sync_restored()}</p>
				{:else if status?.lifecycleState === 'peer_conflict_halted'}
					<p
						class="rounded-control bg-inset p-3 text-sm font-semibold text-state-error"
						role="alert"
					>
						{m.sync_conflict()}
					</p>
				{:else if status?.lifecycleState === 'revoked'}
					<p class="text-sm font-medium text-ink-2" role="status">{m.sync_revoked()}</p>
				{/if}
			</header>
		{/if}

		<ConfigurationSyncDecisions
			{worksite}
			{status}
			{active}
			{account}
			{form}
			{ui}
			{joinHost}
			{requestInvites}
			{focusNextDecision}
		/>

		{#if active && status && !status.needsSetup}
			<ConfigurationSyncDevices {status} {form} {ui} {requestInvites} />
			<div
				class="flex flex-wrap items-center justify-between gap-3 border-t border-rule pt-4 text-sm"
			>
				<div class="flex flex-wrap items-center gap-2 text-ink-3">
					{#if status.mode === 'always_available_dropbox'}
						<span>
							{linkedAccount ? m.sync_account() + ': ' + linkedAccount : m.sync_account()}
						</span>
						<a class="underline" href={resolve('/settings#privacy')}>{m.sync_manage_settings()}</a>
					{:else}
						<span>{m.sync_direct_body()}</span>
					{/if}
				</div>
				<Button
					variant="outline"
					size="sm"
					onclick={(event) => joinHost.request('join', event.currentTarget)}
				>
					{m.sync_join_another()}
				</Button>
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
</div>

<ConfigurationSyncDialogs
	worksiteName={worksite.name}
	{status}
	busy={form.busy}
	error={form.error}
	ticket={form.ticket}
	expiry={form.expiry}
	copied={form.copied}
	remaining={form.remaining}
	onCopyTicket={form.copy}
	bind:inviteOpen={ui.inviteOpen}
	bind:inviteTarget={ui.inviteTarget}
	onCreateInvite={ui.createInvite}
	adoptionOpen={!!ui.adoption}
	adoptionBranch={ui.adoptionBranch}
	adoptionFresh={ui.adoptionFresh}
	onCloseAdoption={ui.closeAdoption}
	onConfirmAdoption={async () => {
		await ui.confirmAdoption();
		await focusNextDecision();
	}}
	bind:turnOffOpen={ui.turnOffOpen}
	onConfirmTurnOff={() => {
		ui.turnOffOpen = false;
		void form.run({ action: 'disable' });
	}}
	revoking={ui.revoking}
	bind:revokeTyped={ui.revokeTyped}
	revokeArmed={ui.revokeArmed}
	onCloseRevoke={ui.closeRevoke}
	onConfirmRevoke={ui.confirmRevoke}
/>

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
