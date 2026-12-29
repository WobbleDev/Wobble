<script lang="ts">
	import { rowInset } from '#lib/features/settings/row-styles.ts';
	import { onDestroy } from 'svelte';
	import CopyLabel from '#lib/shared/ui/copy-label.svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { CopyFeedback } from '#lib/shared/text/copy-feedback.svelte.ts';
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
		<dl class="grid grid-cols-2 border-t border-rule @lg:grid-cols-4">
			{#each aboutRows as row, index (row.key)}
				<div
					class="grid min-w-0 content-start gap-1 px-5 py-4 {index >= 2
						? 'border-t border-rule @lg:border-t-0'
						: ''} {index % 2 === 1 ? 'border-l border-rule' : ''} {index === 2
						? '@lg:border-l @lg:border-rule'
						: ''}"
				>
					<dt class="key min-w-0 break-words">{row.key}</dt>
					<dd
						class="min-w-0 font-mono text-sm wrap-anywhere text-ink tabular-nums"
						class:font-semibold={index === 0}
						data-selectable
					>
						{row.value}
					</dd>
				</div>
			{/each}
		</dl>
	{/if}
	<div
		id="about-licences"
		data-row="about-licences"
		class="flex flex-wrap items-center justify-between gap-3 border-t {rowInset}"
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
				tapTarget="regular"
				onclick={() => (licencesOpen = true)}
			>
				{m.settings_licences_button()}
			</Button>
			<Button
				type="button"
				variant="outline"
				tapTarget="regular"
				disabled={!canCopy}
				onclick={() =>
					void copy.copy(diagnosticText(runtime.value, m.settings_unavailable_value()))}
			>
				<CopyLabel
					copiedLabel={m.settings_copied()}
					copied={copy.copied}
					label={m.settings_copy_details()}
				/>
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
