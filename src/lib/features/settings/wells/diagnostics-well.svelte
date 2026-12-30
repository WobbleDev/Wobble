<script lang="ts">
	import { onDestroy } from 'svelte';
	import CopyLabel from '#lib/shared/ui/copy-label.svelte';
	import FolderOpen from '@lucide/svelte/icons/folder-open';
	import { dataErrorCopy, revealLogFolder, type DataErrorCopy } from '#lib/client/data-api.ts';
	import { core } from '#lib/client/generated/core.ts';
	import { isDesktopApp } from '#lib/client/call.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { CopyFeedback } from '#lib/shared/text/copy-feedback.svelte.ts';
	import DataErrorNotice from '../data-error-notice.svelte';
	import { diagnosticText, type RuntimeReading } from '../runtime-details.ts';
	import SettingsRow from '../settings-row.svelte';
	import SettingsWell from '../settings-well.svelte';

	let { runtime }: { runtime: RuntimeReading } = $props();

	/* Copy reads the running identity, so it waits for the read and stays off when it failed. */
	const canCopy = $derived(!runtime.loading && runtime.error === null);

	const copy = new CopyFeedback();
	const copyLogs = new CopyFeedback();
	onDestroy(() => {
		copy.dispose();
		copyLogs.dispose();
	});

	let logNotice = $state('');
	let logError = $state<DataErrorCopy | null>(null);

	/* The core reads its own log, so what lands on the clipboard is exactly what the file holds. */
	async function copyRecentLogs(): Promise<void> {
		logNotice = '';
		logError = null;
		try {
			const { lines } = await core.readLogs(null);
			if (lines.length === 0) {
				logNotice = m.settings_logs_empty();
				return;
			}
			await copyLogs.copy(lines.join('\n'));
		} catch (error) {
			logError = dataErrorCopy(error, m.settings_logs_error());
		}
	}

	async function openLogFolder(): Promise<void> {
		logError = null;
		try {
			await revealLogFolder();
		} catch (error) {
			logError = dataErrorCopy(error, m.settings_data_error_show_log());
		}
	}
</script>

<SettingsWell
	id="diagnostics"
	title={m.settings_diagnostics_title()}
	description={m.settings_diagnostics_description()}
>
	<SettingsRow
		id="dx-copy"
		title={m.settings_copy_diagnostics_title()}
		description={m.settings_copy_diagnostics_description()}
	>
		<Button
			type="button"
			variant="outline"
			tapTarget="regular"
			disabled={!canCopy}
			onclick={() => void copy.copy(diagnosticText(runtime.value, m.settings_unavailable_value()))}
		>
			<CopyLabel
				copiedLabel={m.settings_copied()}
				copied={copy.copied}
				label={m.settings_copy_info()}
			/>
		</Button>
		{#if copy.error}
			<p role="alert" class="text-sm text-state-error">{copy.error}</p>
		{/if}
		{#if runtime.error}
			<DataErrorNotice error={runtime.error} />
		{/if}
	</SettingsRow>
	{#if canCopy}
		<details class="mx-6 mb-4 min-w-0 rounded-control bg-inset text-sm">
			<summary
				class="flex min-h-tap cursor-pointer items-center px-3 py-2 text-ink-2 md:min-h-0 coarse:min-h-tap"
			>
				{m.settings_diagnostics_title()}
			</summary>
			<pre
				class="max-w-full px-3 pb-3 font-mono text-xs leading-relaxed wrap-anywhere whitespace-pre-wrap text-ink tabular-nums select-text"
				data-selectable>{diagnosticText(runtime.value, m.settings_unavailable_value())}</pre>
		</details>
	{/if}
	<SettingsRow
		id="dx-logs"
		title={m.settings_log_files_title()}
		description={m.settings_log_files_description()}
	>
		{#if isDesktopApp()}
			<Button type="button" variant="outline" tapTarget="regular" onclick={openLogFolder}>
				<FolderOpen aria-hidden="true" class="size-4" />
				{m.settings_open_log_folder()}
			</Button>
		{/if}
		<Button
			type="button"
			variant="outline"
			tapTarget="regular"
			onclick={() => void copyRecentLogs()}
		>
			<CopyLabel
				copiedLabel={m.settings_copied()}
				copied={copyLogs.copied}
				label={m.settings_copy_logs()}
			/>
		</Button>
		{#if logNotice}
			<p role="status" class="w-full text-sm text-ink-2" data-testid="log-notice">{logNotice}</p>
		{/if}
		{#if copyLogs.error}
			<p role="alert" class="w-full text-sm text-state-error">{copyLogs.error}</p>
		{/if}
		{#if logError}
			<div class="w-full"><DataErrorNotice error={logError} /></div>
		{/if}
	</SettingsRow>
</SettingsWell>
