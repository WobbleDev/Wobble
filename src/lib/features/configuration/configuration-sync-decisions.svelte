<script lang="ts">
	import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
	import type { SyncInvitation } from '#lib/client/generated/SyncInvitation.ts';
	import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SafetyNumber from '#lib/shared/sync/safety-number.svelte';
	import type { JoinDialogHost } from '#lib/shared/sync/join-dialog-host.svelte.ts';
	import { peerMembershipLabel, peerVerificationLabel } from '#lib/shared/sync/status-summary.ts';
	import type { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import ConfigurationSyncSetup from './configuration-sync-setup.svelte';
	import type { createConfigurationSyncState } from './configuration-sync-state.svelte.ts';
	import RecoveryComparison from './recovery-comparison.svelte';
	import { deriveSyncDecisions, needsMembershipEvidence } from './sync-decisions.ts';

	let {
		worksite,
		status,
		active,
		account,
		form,
		ui,
		joinHost,
		requestInvites,
		focusNextDecision
	}: {
		worksite: Worksite;
		status: SyncStatus | undefined;
		active: boolean;
		account: SyncAccount | undefined;
		form: ReturnType<typeof createSyncControls>;
		ui: ReturnType<typeof createConfigurationSyncState>;
		joinHost: JoinDialogHost;
		requestInvites: SyncInvitation[];
		focusNextDecision: () => Promise<void>;
	} = $props();

	let evidence = $state('');
	const decisions = $derived(deriveSyncDecisions(status));
	const showEvidence = $derived(needsMembershipEvidence(status));
	const restoreProposedAction = $derived(
		ui.restoredChoice === 'new'
			? m.sync_start()
			: ui.restoredChoice === 'reconnect'
				? m.sync_reconnect()
				: ui.restoredChoice === 'local'
					? m.sync_keep()
					: undefined
	);
</script>

{#if decisions.length > 0 && status && status.mode !== 'off'}
	<ol class="grid min-w-0 gap-3" data-sync-decisions>
		{#if status.lifecycleState === 'needs_relink'}
			<li class="grid min-w-0 gap-2" data-sync-decision="blocker_relink">
				<div class="flex flex-wrap items-center gap-2">
					<Button
						class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
						data-sync-decision-action
						disabled={form.busy}
						onclick={async () => {
							await form.run({ action: 'link' });
							await focusNextDecision();
						}}
					>
						{form.busy ? m.sync_working() : m.sync_link()}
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
			</li>
		{:else if status.lifecycleState === 'disconnected_after_restore'}
			<li class="grid min-w-0 gap-3" data-sync-decision="blocker_restore">
				<RecoveryComparison
					worksiteName={worksite.name}
					{status}
					proposedAction={restoreProposedAction}
				/>
				<div class="grid min-w-0 gap-3 md:grid-cols-3">
					<div class="grid min-w-0 content-start gap-2 rounded-control border border-rule p-4">
						<h3 class="text-sm font-medium">{m.sync_keep()}</h3>
						<p class="text-sm text-ink-3">{m.sync_local_body()}</p>
						<Button
							variant="outline"
							class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
							data-sync-decision-action
							disabled={form.busy}
							onclick={async () => {
								ui.restoredChoice = 'local';
								await form.run({ action: 'localOnly' });
								await focusNextDecision();
							}}
						>
							{m.sync_keep()}
						</Button>
					</div>
					<div class="grid min-w-0 content-start gap-2 rounded-control border border-rule p-4">
						<h3 class="text-sm font-medium">{m.sync_reconnect()}</h3>
						<p class="text-sm text-ink-3">{m.sync_reconnect_body()}</p>
						<Button
							variant="outline"
							class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
							data-sync-decision-action
							disabled={form.busy}
							onclick={(event) => {
								ui.restoredChoice = 'reconnect';
								joinHost.request('replace', event.currentTarget);
							}}
						>
							{m.sync_reconnect()}
						</Button>
					</div>
					<div class="grid min-w-0 content-start gap-2 rounded-control border border-rule p-4">
						<h3 class="text-sm font-medium">{m.sync_start()}</h3>
						<p class="text-sm text-ink-3">{m.sync_start_body()}</p>
						<Button
							variant="outline"
							class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
							data-sync-decision-action
							disabled={form.busy}
							aria-expanded={ui.restoredChoice === 'new'}
							onclick={() => (ui.restoredChoice = 'new')}
						>
							{m.sync_start()}
						</Button>
					</div>
				</div>
				{#if ui.restoredChoice === 'new'}
					<div class="grid min-w-0 gap-3 rounded-control border border-rule bg-inset p-4">
						<ConfigurationSyncSetup {worksite} {account} {form} {ui} />
					</div>
				{/if}
			</li>
		{:else if status.lifecycleState === 'peer_conflict_halted'}
			<li class="grid min-w-0 gap-3" data-sync-decision="blocker_conflict">
				<RecoveryComparison worksiteName={worksite.name} {status} branch={ui.adoptionBranch} />
				<p class="text-sm text-ink-3">{m.sync_branch_body()}</p>
				<p class="rounded-control border border-rule bg-inset p-3 font-medium tabular-nums">
					{m.sync_queue({ count: status.queued })}
				</p>
				<strong>{m.sync_devices()}</strong>
				{#each status.peers as peer (peer.deviceId)}<p class="min-w-0 break-words">
						{peer.deviceName} <code class="break-all">{peer.deviceId}</code>
					</p>{/each}
				<div class="grid min-w-0 gap-3 md:grid-cols-2">
					{#each status.conflictBranches as branch, index (branch.branchId)}
						{@const letter = String.fromCharCode(65 + index)}
						{@const label = m.sync_branch_name({ letter })}
						<div
							class="grid min-w-0 content-start gap-2 rounded-control border border-rule p-4"
							data-conflict-branch
						>
							<div class="flex flex-wrap items-center justify-between gap-2">
								<h3 class="text-sm font-semibold">{label}</h3>
								<SafetyNumber value={branch.safetyNumber} />
							</div>
							<p class="text-sm break-words text-ink-2">
								{m.sync_branch_revoked({
									signer: branch.signerDeviceName,
									revoked: branch.revokedDeviceNames.join(', ')
								})}
							</p>
							{#if branch.canAdopt && status.review}
								<Button
									class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
									data-sync-decision-action
									disabled={form.busy}
									onclick={() => ui.openAdoption(branch)}
								>
									{m.sync_keep_branch({ label })}
								</Button>
							{/if}
						</div>
					{/each}
				</div>
				<div class="min-w-0">
					<Button
						variant="outline"
						class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
						data-sync-decision-action
						disabled={form.busy}
						onclick={async () => {
							await form.run({ action: 'localOnly' });
							await focusNextDecision();
						}}
					>
						{m.sync_private()}
					</Button>
				</div>
			</li>
		{:else if status.lifecycleState === 'revoked'}
			<li class="grid min-w-0 gap-2" data-sync-decision="blocker_revoked">
				<div class="min-w-0">
					<Button
						class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
						data-sync-decision-action
						disabled={form.busy}
						onclick={async () => {
							await ui.acknowledge();
							await focusNextDecision();
						}}
					>
						{m.sync_ack()}
					</Button>
				</div>
			</li>
		{:else if active && status.needsSetup}
			<li class="flex min-w-0 flex-wrap items-center gap-2" data-sync-decision="blocker_setup">
				<Button
					class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
					data-sync-decision-action
					disabled={form.busy}
					onclick={async () => {
						await form.run({ action: 'enable', mode: 'always_available_dropbox' });
						await focusNextDecision();
					}}
				>
					{m.sync_setup()}
				</Button>
				<Button
					variant="outline"
					class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
					disabled={form.busy}
					onclick={() => (ui.turnOffOpen = true)}
				>
					{m.sync_turn_off()}
				</Button>
			</li>
		{/if}

		{#if showEvidence}
			<li
				class="grid min-w-0 gap-2 rounded-control border border-rule p-4"
				data-sync-decision="evidence"
			>
				<p class="text-sm">{m.sync_proof_help()}</p>
				<Button
					variant="outline"
					class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
					data-sync-decision-action
					disabled={form.busy}
					onclick={() => void form.run({ action: 'exportEvidence' })}
				>
					{m.sync_proof()}
				</Button>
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
						class="h-auto min-h-9 max-w-full py-2 whitespace-normal"
						disabled={form.busy || !evidence.trim()}
						onclick={() => void form.run({ action: 'checkEvidence', proof: evidence.trim() })}
					>
						{m.sync_compare()}
					</Button>
				{/if}
			</li>
		{/if}

		{#if requestInvites.length > 0}
			<li class="grid min-w-0 gap-2" data-sync-decision="approval_requests">
				<h3 class="text-sm font-semibold">{m.sync_pending_requests()}</h3>
				<ul class="grid min-w-0 gap-3 lg:grid-cols-2">
					{#each requestInvites as invite (invite.inviteId)}
						{@const requestDecision = decisions.find(
							(d) => d.kind === 'approval_request' && d.invite?.inviteId === invite.inviteId
						)}
						{@const requestActionable = requestDecision?.actionable ?? false}
						<li
							class="grid min-w-0 content-start gap-3 rounded-control border border-s-2 border-rule border-s-ink bg-inset p-4"
							data-request-row={invite.inviteId}
						>
							<div class="flex flex-wrap items-center justify-between gap-2">
								<strong class="text-sm break-words">
									{invite.requesterName ?? invite.requester ?? m.sync_requester_fallback()}
								</strong>
								<Badge variant="secondary">{peerMembershipLabel('pending')}</Badge>
							</div>
							<div class="grid gap-0.5 text-xs">
								<span class="key">{m.sync_verification()}</span>
								<span class="text-ink-2">
									{peerVerificationLabel({
										thisComputer: false,
										safetyNumber: invite.safetyNumber
									})}
								</span>
							</div>
							{#if invite.safetyNumber}
								<div class="grid gap-1">
									<span class="key">{m.sync_safety_number()}</span>
									<SafetyNumber value={invite.safetyNumber} />
									<p class="text-xs text-ink-3">{m.sync_safety_hint()}</p>
								</div>
							{/if}
							{#if requestActionable}
								<div class="flex flex-wrap items-center gap-2">
									<Button
										size="sm"
										data-sync-decision-action
										disabled={form.busy}
										onclick={async () => {
											await form.run({ action: 'approve', inviteId: invite.inviteId });
											await focusNextDecision();
										}}
									>
										{m.sync_approve()}
									</Button>
									<Button
										size="sm"
										variant="outline"
										data-sync-decision-action
										disabled={form.busy}
										onclick={async () => {
											await form.run({ action: 'decline', inviteId: invite.inviteId });
											await focusNextDecision();
										}}
									>
										{m.sync_decline()}
									</Button>
								</div>
							{:else if requestDecision?.reason}
								<p class="text-xs text-ink-3" data-request-blocked>{requestDecision.reason}</p>
							{/if}
						</li>
					{/each}
				</ul>
			</li>
		{/if}
	</ol>
{/if}
