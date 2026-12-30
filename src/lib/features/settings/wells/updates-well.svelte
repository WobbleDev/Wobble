<script lang="ts">
	import { getContext } from 'svelte';
	import { isDesktopApp } from '#lib/client/call.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { rowInset } from '../row-styles.ts';
	import type { RuntimeReading } from '../runtime-details.ts';
	import SettingsRow from '../settings-row.svelte';
	import SettingsWell from '../settings-well.svelte';
	import { updatesContextKey, type Updates } from '../updates.svelte.ts';

	let { runtime }: { runtime: RuntimeReading } = $props();

	const updates = getContext<Updates | undefined>(updatesContextKey);
	const desktop = isDesktopApp();

	const installedVersion = $derived(runtime.value?.appVersion ?? '—');

	const statusText = $derived.by(() => {
		if (!desktop) return m.settings_update_desktop_only();
		if (!updates?.enabled) return m.settings_update_dev_disabled();
		if (updates.phase === 'checking') return m.settings_update_checking();
		if (updates.phase === 'up-to-date') return m.settings_update_up_to_date();
		if (updates.phase === 'downloading' && updates.available) {
			const total = updates.progress?.total;
			const downloaded = updates.progress?.downloaded ?? 0;
			if (total && total > 0) {
				const percent = Math.min(100, Math.round((downloaded / total) * 100));
				return m.settings_update_downloading_percent({
					version: updates.available.version,
					percent: String(percent)
				});
			}
			return m.settings_update_downloading({ version: updates.available.version });
		}
		if (updates.available) {
			return m.settings_update_available({ version: updates.available.version });
		}
		return undefined;
	});

	const errorCopy = $derived.by(() => {
		if (!updates?.errorKind) return '';
		if (updates.errorKind === 'check') return m.settings_update_error_check();
		if (updates.errorKind === 'signature') return m.settings_update_error_signature();
		if (updates.errorKind === 'safety_copy') return m.settings_update_error_safety_copy();
		if (updates.errorKind === 'install') return m.settings_update_error_install();
		return m.settings_update_error_download();
	});
</script>

<SettingsWell id="updates" title={m.settings_updates_title()}>
	<SettingsRow
		id="upd-check"
		title={m.settings_update_installed_version({ version: installedVersion })}
		description={statusText}
	>
		<span class="sr-only" role="status" aria-live="polite" aria-atomic="true">{statusText}</span>
		{#if updates?.enabled}
			<Button
				type="button"
				variant="outline"
				tapTarget="regular"
				disabled={updates.busy}
				onclick={() => void updates.checkManually()}
			>
				{updates.phase === 'checking'
					? m.settings_update_checking_button()
					: m.settings_update_check_button()}
			</Button>
		{/if}
	</SettingsRow>
	{#if updates?.available}
		<SettingsRow
			id="upd-available"
			title={m.settings_update_available_heading({ version: updates.available.version })}
			stacked
		>
			<div class="grid w-full min-w-0 gap-3">
				{#if updates.available.notes.trim()}
					<p class="max-w-prose text-sm whitespace-pre-wrap text-ink-2" data-selectable>
						{updates.available.notes}
					</p>
				{/if}
				<div>
					<Button
						type="button"
						variant="default"
						tapTarget="regular"
						disabled={updates.busy}
						onclick={() => void updates.installAndRestart()}
					>
						{updates.phase === 'downloading'
							? m.settings_update_downloading_button()
							: m.settings_update_install_button()}
					</Button>
				</div>
			</div>
		</SettingsRow>
	{/if}
	{#if errorCopy}
		<div class="border-t {rowInset}">
			<p role="alert" class="text-sm font-medium text-state-error">{errorCopy}</p>
		</div>
	{/if}
</SettingsWell>
