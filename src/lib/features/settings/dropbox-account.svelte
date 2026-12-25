<script lang="ts">
	import { getContext, onMount } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { resolve } from '$app/paths';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { core } from '#lib/client/generated/core.ts';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SettingsRow from './settings-row.svelte';

	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const form = createSyncControls({
		account: () => core.syncAccount(null),
		action: (command) => core.sync(command),
		reload: sync.load,
		activate: async () => {}
	});
	onMount(form.start);

	let unlinkOpen = $state(false);
	let switching = $state(false);
	const account = $derived(sync.account ?? form.account);
	const worksiteNames = $derived(
		new Map(
			((page.data.worksites ?? []) as Worksite[]).map((worksite) => [worksite.id, worksite.name])
		)
	);
	const dropboxWorksites = $derived(
		(account?.worksites ?? []).filter(
			(summary) =>
				summary.mode === 'always_available_dropbox' &&
				(summary.lifecycleState === 'active' || summary.lifecycleState === 'needs_relink')
		)
	);
	const unlinkAffectedWorksites = $derived(
		dropboxWorksites.filter((summary) => summary.lifecycleState === 'active')
	);
	const unlinkAffectedNames = $derived(
		unlinkAffectedWorksites.map(
			(summary) => worksiteNames.get(summary.worksiteId) ?? summary.worksiteId
		)
	);
	const linkedLabel = $derived(account?.email ?? account?.accountId ?? null);

	const activeWorksite = getActiveWorksite();

	async function openWorksiteSync(worksiteId: string) {
		if (switching) return;
		switching = true;
		try {
			const activeId = (page.data.worksite as Worksite | null)?.id;
			if (worksiteId !== activeId) {
				await activeWorksite.open(worksiteId, { goto: resolve('/configuration#sync') });
			} else {
				await goto(resolve('/configuration#sync'));
			}
		} finally {
			switching = false;
		}
	}

	async function unlink() {
		await form.run({ action: 'unlink' });
		unlinkOpen = false;
	}
</script>

<SettingsRow
	id="prv-dropbox"
	title={m.settings_dropbox_title()}
	description={account?.configured === false
		? m.settings_dropbox_unconfigured()
		: account && !linkedLabel
			? m.settings_dropbox_not_linked()
			: m.settings_dropbox_description()}
	stacked
>
	{#if linkedLabel}
		<p
			class="w-full font-mono text-sm font-medium wrap-anywhere text-ink select-text"
			data-selectable
			data-dropbox-account
		>
			{linkedLabel}
		</p>
		<div class="flex flex-wrap items-center gap-2 text-sm">
			{#if dropboxWorksites.length === 0}
				<span class="text-ink-3">{m.settings_dropbox_unused()}</span>
			{:else}
				{#each dropboxWorksites as summary (summary.worksiteId)}
					{@const worksiteName = worksiteNames.get(summary.worksiteId) ?? summary.worksiteId}
					<button
						type="button"
						disabled={switching}
						onclick={() => void openWorksiteSync(summary.worksiteId)}
						class="inline-flex min-h-tap cursor-pointer items-center rounded-full border border-rule bg-inset px-2.5 py-1 text-xs font-medium text-ink-2 hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring focus-visible:outline-solid disabled:opacity-60 md:min-h-0"
						data-dropbox-used-by={summary.worksiteId}
					>
						{m.settings_dropbox_used_by_badge({ name: worksiteName })}
					</button>
				{/each}
			{/if}
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<Button
				type="button"
				variant="outline"
				class="min-h-tap md:min-h-9"
				disabled={form.busy}
				onclick={() => (unlinkOpen = true)}
			>
				{m.sync_unlink()}
			</Button>
		</div>
	{:else if account?.configured}
		<div class="flex flex-wrap items-center gap-2">
			<Button
				type="button"
				class="min-h-tap md:min-h-9"
				disabled={form.busy}
				onclick={() => void form.run({ action: 'link' })}
			>
				{m.sync_link()}
			</Button>
		</div>
	{/if}
	{#if form.busy}
		<p role="status" class="text-sm text-ink-3">{m.sync_working()}</p>
	{/if}
	{#if form.error}
		<p role="alert" class="text-sm text-state-error">{form.error}</p>
	{/if}
</SettingsRow>

<AlertDialog.Root bind:open={unlinkOpen}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.settings_dropbox_unlink_title()}</AlertDialog.Title>
			<AlertDialog.Description>{m.settings_dropbox_unlink_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if unlinkAffectedNames.length > 0}
			<p class="text-sm text-ink-2">
				{m.settings_dropbox_affected({ worksites: unlinkAffectedNames.join(', ') })}
			</p>
		{/if}
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action disabled={form.busy} onclick={() => void unlink()}>
				{m.sync_unlink()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
