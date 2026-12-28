<script lang="ts">
	import Check from '@lucide/svelte/icons/check';
	import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { createSyncControls } from '#lib/shared/sync/sync-controls.svelte.ts';
	import type { createConfigurationSyncState } from './configuration-sync-state.svelte.ts';

	let {
		worksite,
		account,
		form,
		ui
	}: {
		worksite: Worksite;
		account: SyncAccount | undefined;
		form: ReturnType<typeof createSyncControls>;
		ui: ReturnType<typeof createConfigurationSyncState>;
	} = $props();

	const choices = $derived([
		{ mode: 'off' as const, title: m.sync_local(), body: m.sync_local_body() },
		{
			mode: 'always_available_dropbox' as const,
			title: m.sync_dropbox(),
			body: m.sync_dropbox_body()
		},
		{ mode: 'direct_arti' as const, title: m.sync_direct(), body: m.sync_direct_body() }
	]);
	const dropboxDisabled = $derived(account?.configured === false);
</script>

<div class="grid gap-1">
	<Field.FieldSet>
		<Field.FieldLegend class="sr-only">{m.sync_modes_heading()}</Field.FieldLegend>
		<div class="grid w-full grid-cols-1 gap-3 sm:grid-cols-3">
			{#each choices as choice (choice.mode)}
				<label
					class="group/cell relative flex min-h-tap min-w-0 cursor-pointer flex-col items-start gap-1 rounded-control border border-rule-strong bg-panel px-4 py-3 text-left transition-colors duration-(--motion-fast) hover:not-has-disabled:bg-hover has-checked:border-action has-checked:bg-inset has-checked:text-ink has-checked:hover:bg-inset has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-focus has-focus-visible:outline-solid has-disabled:cursor-not-allowed has-disabled:opacity-60"
				>
					<input
						type="radio"
						name="sync-mode-{worksite.id}"
						class="absolute inset-0 z-10 h-full w-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
						value={choice.mode}
						bind:group={form.mode}
						disabled={form.busy || (choice.mode === 'always_available_dropbox' && dropboxDisabled)}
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

{#if form.mode !== 'off'}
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
{/if}
