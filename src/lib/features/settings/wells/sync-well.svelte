<script lang="ts">
	import { onMount, getContext } from 'svelte';
	import { invalidateAll } from '$app/navigation';
	import { m } from '#lib/paraglide/messages.js';
	import { syncAction, syncAccount } from '#lib/client/sync-api.ts';
	import { setActiveWorksite } from '#lib/client/worksite-api.ts';
	import type { SyncCommand } from '#lib/client/generated/SyncCommand.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import SettingsRow from '../settings-row.svelte';
	import { createSyncControls } from '../sync-controls.svelte.ts';

	let { name }: { name: string } = $props();
	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const site = $derived(sync.status);
	const form = createSyncControls({
		account: syncAccount,
		action: syncAction,
		reload: sync.load,
		activate: async (id) => {
			await setActiveWorksite(id);
			await invalidateAll();
		}
	});
	onMount(form.start);
	let target = $state('');
	let code = $state('');
	let proof = $state('');
	let recovery = $state(false);
	let confirm = $state<{ command: SyncCommand; title: string; body: string }>();
	const choices = $derived([
		{ mode: 'off', title: m.sync_local(), body: m.sync_local_body() },
		{ mode: 'always_available_dropbox', title: m.sync_dropbox(), body: m.sync_dropbox_body() },
		{ mode: 'direct_arti', title: m.sync_direct(), body: m.sync_direct_body() }
	] as const);
	const restored = $derived(site?.lifecycleState === 'disconnected_after_restore');
	const halted = $derived(site?.lifecycleState === 'peer_conflict_halted');
</script>

{#snippet modes()}
	<div class="grid w-full min-w-0 gap-2">
		{#each choices as choice (choice.mode)}
			<label
				class="flex cursor-pointer items-start gap-3 rounded-md border border-rule p-3 has-checked:bg-inset has-disabled:opacity-60"
			>
				<input
					type="radio"
					name="sync-mode"
					class="mt-1"
					value={choice.mode}
					bind:group={form.mode}
					disabled={form.busy ||
						(choice.mode === 'always_available_dropbox' && !form.account?.accountId)}
				/>
				<span class="grid gap-1 text-sm"
					><strong>{choice.title}</strong><span class="text-ink-3">{choice.body}</span></span
				>
			</label>
		{/each}
		<Button
			disabled={form.busy || form.mode === 'off'}
			onclick={() => {
				recovery = false;
				void form.run({ action: 'enable', mode: form.mode });
			}}>{restored ? m.sync_start() : m.sync_enable()}</Button
		>
	</div>
{/snippet}
{#snippet join(replace: boolean)}
	<div class="grid w-full min-w-0 gap-2">
		<Input
			aria-label={m.sync_paste()}
			placeholder={m.sync_paste()}
			autocomplete="off"
			spellcheck={false}
			bind:value={code}
		/>
		{#if form.submitted && form.submitted === code.trim()}<p role="status">
				{m.sync_pending()}
			</p>{/if}
		<Button
			disabled={!code.trim() || form.busy}
			onclick={() => {
				confirm = form.joinPrompt(code, replace);
				if (confirm) recovery = false;
			}}
			>{form.submitted && form.submitted === code.trim()
				? m.sync_check()
				: replace
					? m.sync_replace()
					: m.sync_submit()}</Button
		>
	</div>
{/snippet}

<section id="sync" aria-labelledby="sync-title" class="grid scroll-mt-6 border-t border-rule">
	<header class="grid gap-1 px-6 py-4">
		<h3 class="section-title" id="sync-title">{m.sync_title()}</h3>
		<p class="max-w-prose text-sm text-ink-3">{m.sync_privacy()}</p>
		{#if form.account?.configured}<p class="max-w-prose text-sm text-ink-3">
				{m.sync_permission()}
			</p>{/if}
	</header>
	<SettingsRow
		id="sync-account"
		title={m.sync_account()}
		description={form.account?.accountId ??
			(form.account && !form.account.configured ? m.sync_unconfigured() : undefined)}
	>
		{#if form.account?.accountId}
			<Button
				variant="outline"
				disabled={form.busy}
				onclick={() =>
					(confirm = {
						command: { action: 'unlink' },
						title: m.sync_unlink(),
						body: m.sync_unlink_body()
					})}>{m.sync_unlink()}</Button
			>
		{/if}
		{#if form.account?.configured && (!form.account.accountId || site?.lifecycleState === 'needs_relink')}
			<Button disabled={form.busy} onclick={() => void form.run({ action: 'link' })}
				>{m.sync_link()}</Button
			>
		{/if}
	</SettingsRow>
	{#if site?.worksiteId}
		<SettingsRow id="sync-site" title={m.sync_site({ name })} stacked>
			{#if site.needsSetup && site.lifecycleState === 'active'}
				<Button
					disabled={form.busy}
					onclick={() => void form.run({ action: 'enable', mode: 'always_available_dropbox' })}
					>{m.sync_setup()}</Button
				>
			{:else if sync.notice}
				<p class="text-sm font-medium text-state-error">{sync.notice}</p>
				{#if restored || halted}
					<Button disabled={form.busy} onclick={() => (recovery = true)}>{m.sync_resolve()}</Button>
				{:else if site.lifecycleState === 'revoked'}
					<Button disabled={form.busy} onclick={() => void form.run({ action: 'acknowledge' })}
						>{m.sync_ack()}</Button
					>
				{/if}
			{:else if site.mode === 'off'}
				{@render modes()}
			{:else}
				<p class="text-sm">{site.mode === 'direct_arti' ? m.sync_direct() : m.sync_dropbox()}</p>
			{/if}
			{#if site.mode !== 'off' && (site.lifecycleState === 'active' || site.lifecycleState === 'needs_relink')}
				<Button
					variant="outline"
					disabled={form.busy}
					onclick={() =>
						(confirm = {
							command: { action: 'disable' },
							title: m.sync_disable(),
							body: m.sync_disable_body()
						})}>{m.sync_disable()}</Button
				>
			{/if}
		</SettingsRow>
		{#if site.mode === 'direct_arti' && (site.lifecycleState === 'active' || halted) && site.revoked.length}
			<SettingsRow id="sync-proof" stacked title={m.sync_proof()} description={m.sync_proof_help()}>
				<Button disabled={form.busy} onclick={() => void form.run({ action: 'exportEvidence' })}
					>{m.sync_proof()}</Button
				>
				{#if form.proof}<Input
						readonly
						aria-label={m.sync_proof()}
						value={form.proof}
						onclick={(e) => e.currentTarget.select()}
					/>{/if}
				{#if !halted}<Input
						aria-label={m.sync_compare()}
						bind:value={proof}
						autocomplete="off"
						spellcheck={false}
					/>
					<Button
						disabled={form.busy || !proof.trim()}
						onclick={() => void form.run({ action: 'checkEvidence', proof: proof.trim() })}
						>{m.sync_compare()}</Button
					>{/if}
			</SettingsRow>
		{/if}
		{#if site.mode !== 'off' && site.lifecycleState === 'active' && !site.needsSetup}
			<SettingsRow id="sync-invite" title={m.sync_invite()} stacked>
				<div class="grid w-full min-w-0 gap-3">
					{#if site.mode === 'always_available_dropbox'}<Input
							type="email"
							aria-label={m.sync_email()}
							placeholder={m.sync_email()}
							bind:value={target}
						/>{/if}
					<Button
						disabled={form.busy || (site.mode === 'always_available_dropbox' && !target.trim())}
						onclick={() => void form.run({ action: 'invite', target: target.trim() })}
						>{m.sync_create()}</Button
					>
					{#if form.ticket}
						<Input
							readonly
							value={form.ticket}
							aria-label={m.sync_code()}
							onclick={(e) => e.currentTarget.select()}
						/>
						<div class="flex flex-wrap items-center gap-2 text-sm">
							<Button variant="outline" onclick={() => void form.copy()}
								>{form.copied ? m.sync_copied() : m.sync_copy()}</Button
							>
							{form.remaining(form.expiry)}
						</div>
					{/if}
					{#each site.invites as invite (invite.inviteId)}
						<div class="flex flex-wrap items-center gap-2 border-t border-rule pt-3 text-sm">
							<span class="min-w-0 flex-1 break-all">{invite.target ?? invite.inviteId}</span>
							{#if invite.requester}
								<span class="break-all">{m.sync_request()} {invite.requester}</span>
								<Button
									disabled={form.busy}
									onclick={() => void form.run({ action: 'approve', inviteId: invite.inviteId })}
									>{m.sync_approve()}</Button
								>
								<Button
									disabled={form.busy}
									variant="outline"
									onclick={() => void form.run({ action: 'decline', inviteId: invite.inviteId })}
									>{m.sync_decline()}</Button
								>
							{:else}
								<span>{form.remaining(invite.expiresAt)}</span>
								<Button
									disabled={form.busy}
									variant="outline"
									onclick={() => void form.run({ action: 'cancel', inviteId: invite.inviteId })}
									>{m.sync_cancel()}</Button
								>
							{/if}
						</div>
					{/each}
				</div>
			</SettingsRow>
			<SettingsRow id="sync-devices" title={m.sync_devices()} description={m.sync_equal()} stacked>
				{#each site.active as deviceId (deviceId)}
					<div class="flex w-full items-center justify-between gap-2 text-sm">
						<code class="break-all">{deviceId}</code>
						{#if deviceId === site.deviceId}<strong>{m.sync_this()}</strong>{:else}
							<Button
								variant="outline"
								disabled={form.busy}
								onclick={() =>
									(confirm = {
										command: { action: 'revoke', deviceId },
										title: m.sync_remove(),
										body: m.sync_remove_body()
									})}>{m.sync_remove()}</Button
							>
						{/if}
					</div>
				{/each}
				{#each site.revoked as id (id)}<p class="text-sm break-all text-ink-3">
						{m.sync_removed()} <code>{id}</code>
					</p>{/each}
			</SettingsRow>
		{/if}
	{/if}
	{#if !restored && !halted}
		<SettingsRow id="sync-join" title={m.sync_join()} stacked>{@render join(false)}</SettingsRow>
	{/if}
	{#if form.busy}<p role="status" class="px-6 pb-4 text-sm">{m.sync_working()}</p>{/if}
	{#if form.error || sync.failed}<p role="alert" class="px-6 pb-4 text-sm text-state-error">
			{form.error || m.sync_error()}
		</p>{/if}
	{#if restored && form.submitted}<p role="status" class="px-6 pb-4 text-sm">
			{m.sync_pending()}
		</p>{/if}
</section>

<Dialog.Root bind:open={recovery}>
	<Dialog.Content class="max-h-[85vh] overflow-y-auto">
		<Dialog.Header
			><Dialog.Title>{m.sync_site({ name })}</Dialog.Title><Dialog.Description
				>{halted ? m.sync_branch_body() : m.sync_restored()}</Dialog.Description
			></Dialog.Header
		>
		<Button
			variant="outline"
			onclick={() => {
				recovery = false;
				void form.run({ action: 'localOnly' });
			}}>{halted ? m.sync_private() : m.sync_keep()}</Button
		>
		{#if restored}
			<p class="text-sm">{m.sync_replace_body()}</p>
			{@render join(true)}
			<h3 class="font-medium">{m.sync_start()}</h3>
			{@render modes()}
		{:else if halted}
			<p>{m.sync_queue({ count: site?.queued ?? 0 })}</p>
			<strong>{m.sync_devices()}</strong>
			{#each site?.active ?? [] as id (id)}<code class="break-all">{id}</code>{/each}
			{#each site?.branches ?? [] as branch (branch)}
				<code class="text-xs break-all">{branch}</code>
				<Button
					onclick={() => {
						recovery = false;
						if (site?.review)
							confirm = {
								command: { action: 'adopt', branch, review: site.review },
								title: m.sync_branch(),
								body: m.sync_resume_confirm()
							};
					}}>{m.sync_branch()}</Button
				>
			{/each}
		{/if}
	</Dialog.Content>
</Dialog.Root>
<AlertDialog.Root
	open={!!confirm}
	onOpenChange={(open) => {
		if (!open) confirm = undefined;
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{confirm?.title}</AlertDialog.Title>
			<AlertDialog.Description>{confirm?.body}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				onclick={() => {
					if (confirm) void form.run(confirm.command);
					confirm = undefined;
				}}>{confirm?.title}</AlertDialog.Action
			>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
