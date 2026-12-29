<script lang="ts">
	import { rowInset } from '#lib/features/settings/row-styles.ts';
	import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
	import { page } from '$app/state';
	import { getContext } from 'svelte';
	import { dataErrorCopy, type DataErrorCopy } from '#lib/client/data-api.ts';
	import { resetWindow } from '#lib/client/tauri-window.ts';
	import { isDesktopApp } from '#lib/client/call.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { appSettingsContextKey, type AppSettingsContext } from '#lib/shared/app/app-settings.ts';
	import { m } from '#lib/paraglide/messages.js';
	import DataErrorNotice from '../data-error-notice.svelte';
	import PreferencePreview from '../preference-preview.svelte';
	import SettingsRow from '../settings-row.svelte';
	import SettingsSwitch from '../settings-switch.svelte';
	import SettingsWell from '../settings-well.svelte';

	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	let resettingWindow = $state(false);
	let resetWindowError = $state<DataErrorCopy | null>(null);

	/*
	 * The reset itself belongs to the desktop shell: it clears the saved window state on
	 * disk and moves the window. Outside the shell the well shows a sentence instead.
	 */
	async function resetWindowState(): Promise<void> {
		resettingWindow = true;
		resetWindowError = null;
		try {
			await resetWindow();
		} catch (error) {
			resetWindowError = dataErrorCopy(error, m.settings_data_error_reset_window());
		} finally {
			resettingWindow = false;
		}
	}
</script>

<SettingsWell
	id="general"
	title={m.settings_general_title()}
	description={m.settings_general_description()}
>
	{#if isDesktopApp()}
		<SettingsRow
			id="gen-window"
			title={m.settings_remember_window_title()}
			description={settings.rememberWindow
				? m.settings_window_placed()
				: m.settings_window_default()}
		>
			<Button
				type="button"
				variant="ghost"
				tapTarget="regular"
				disabled={!settings.rememberWindow || resettingWindow}
				onclick={resetWindowState}
			>
				<RotateCcw aria-hidden="true" class="size-4" />
				{m.settings_reset_window()}
			</Button>
			<SettingsSwitch
				checked={settings.rememberWindow}
				onchange={(checked) => void settings.update({ rememberWindow: checked })}
				labelledby="gen-window-title"
			/>
		</SettingsRow>
		{#if resetWindowError}
			<div class="px-6 pb-4"><DataErrorNotice error={resetWindowError} /></div>
		{/if}
		<div class="grid gap-2 border-t {rowInset} text-sm">
			<div class="flex flex-wrap items-center justify-between gap-2">
				<span class="text-ink-3">{m.settings_on_launch()}</span>
				<span class="font-medium text-ink">
					{page.data.worksite ? m.settings_launch_overview() : m.onboarding_create_title()}
				</span>
			</div>
			<div class="flex flex-wrap items-center justify-between gap-3">
				<span class="text-ink-3">{m.settings_window_label()}</span>
				<span class="flex items-center gap-3">
					<span class="font-medium text-ink">
						{settings.rememberWindow
							? m.settings_window_last_position()
							: m.settings_window_default_position()}
					</span>
					<PreferencePreview
						kind="window"
						value={settings.rememberWindow ? 'remembered' : 'default'}
					/>
				</span>
			</div>
		</div>
	{:else}
		<p class="border-t {rowInset} text-sm text-ink-3">
			{m.settings_window_desktop_only()}
		</p>
	{/if}
</SettingsWell>
