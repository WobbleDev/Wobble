<script lang="ts">
	import { onDestroy } from 'svelte';
	import Check from '@lucide/svelte/icons/check';
	import Copy from '@lucide/svelte/icons/copy';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { CopyFeedback } from '../copy-feedback.svelte.ts';
	import DataErrorNotice from '../data-error-notice.svelte';
	import LicencesDialog from '../licences-dialog.svelte';
	import {
		aboutRows as buildAboutRows,
		diagnosticText,
		type RuntimeReading
	} from '../runtime-details.ts';
	import SettingsWell from '../settings-well.svelte';

	let { runtime }: { runtime: RuntimeReading } = $props();

	const aboutRows = $derived(buildAboutRows(runtime.value, m.settings_unavailable_value()));
	/* Copy reads the running identity, so it waits for the read and stays off when it failed. */
	const canCopy = $derived(!runtime.loading && runtime.error === null);
	let licencesOpen = $state(false);
	const copy = new CopyFeedback();
	onDestroy(() => copy.dispose());
</script>

<SettingsWell id="about" title={m.settings_about_title()}>
	{#if runtime.error}
		<div class="px-6 pt-4"><DataErrorNotice error={runtime.error} /></div>
	{/if}
	{#if runtime.loading}
		<p class="border-t border-rule px-6 py-3 text-sm text-ink-3" aria-live="polite">
			{m.settings_reading()}
		</p>
	{:else}
		<dl class="grid grid-cols-2 border-t border-rule md:grid-cols-4">
			{#each aboutRows as row, index (row.key)}
				<div
					class="grid content-start gap-1 px-6 py-4 {index >= 2
						? 'border-t border-rule md:border-t-0'
						: ''} {index % 2 === 1 ? 'border-l border-rule' : ''} {index === 2
						? 'md:border-l md:border-rule'
						: ''}"
				>
					<dt class="key">{row.key}</dt>
					<dd class="num min-w-0 text-sm break-words text-ink" data-selectable>{row.value}</dd>
				</div>
			{/each}
		</dl>
	{/if}
	<div
		id="about-licences"
		data-row="about-licences"
		class="flex flex-wrap items-center justify-between gap-3 border-t border-rule px-6 py-4"
	>
		<div class="grid min-w-0 gap-0.5">
			<p id="about-licences-title" class="text-sm font-medium text-ink">
				{m.settings_licences()}
			</p>
			<p id="about-licences-desc" class="max-w-prose text-sm text-ink-3">
				{m.settings_licences_description()}
			</p>
		</div>
		<div class="flex flex-wrap items-center gap-2">
			<Button
				type="button"
				variant="outline"
				class="min-h-tap md:min-h-9"
				onclick={() => (licencesOpen = true)}
			>
				{m.settings_licences_button()}
			</Button>
			<Button
				type="button"
				variant="outline"
				class="min-h-tap md:min-h-9"
				disabled={!canCopy}
				onclick={() =>
					void copy.copy(diagnosticText(runtime.value, m.settings_unavailable_value()))}
			>
				{#if copy.copied}
					<Check aria-hidden="true" class="size-4" />
					{m.settings_copied()}
				{:else}
					<Copy aria-hidden="true" class="size-4" />
					{m.settings_copy_details()}
				{/if}
			</Button>
		</div>
	</div>
	{#if copy.error}
		<p role="alert" class="border-t border-rule px-6 py-3 text-sm text-state-error">
			{copy.error}
		</p>
	{/if}
</SettingsWell>

<LicencesDialog bind:open={licencesOpen} />
