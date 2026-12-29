<script lang="ts">
	import { getContext } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { appLockContextKey, type AppLock } from '#lib/shared/app/app-lock.svelte.ts';
	import {
		appSettingsContextKey,
		isAutoLockIdlePreference,
		type AppSettingsContext
	} from '#lib/shared/app/app-settings.ts';
	import type { Choice } from '../choice.ts';
	import Picker from '../picker.svelte';
	import SettingsRow from '../settings-row.svelte';
	import SettingsSwitch from '../settings-switch.svelte';
	import SettingsWell from '../settings-well.svelte';

	const appLock = getContext<AppLock>(appLockContextKey);
	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	const idleChoices: Choice[] = $derived([
		{ value: 'off', label: m.settings_lock_after_off() },
		{ value: '1', label: m.settings_lock_after_1() },
		{ value: '5', label: m.settings_lock_after_5() },
		{ value: '15', label: m.settings_lock_after_15() },
		{ value: '30', label: m.settings_lock_after_30() },
		{ value: '60', label: m.settings_lock_after_60() }
	]);
</script>

<SettingsWell id="security" title={m.settings_security_title()}>
	<SettingsRow id="sec-lock-after" title={m.settings_lock_after_title()}>
		<Picker
			rowId="sec-lock-after"
			choices={idleChoices}
			value={settings.autoLockIdle}
			onChange={(value) => {
				if (isAutoLockIdlePreference(value)) void settings.update({ autoLockIdle: value });
			}}
			width="sm:w-48"
		/>
	</SettingsRow>
	<SettingsRow id="sec-lock-sleep" title={m.settings_lock_on_sleep_title()}>
		<SettingsSwitch
			labelledby="sec-lock-sleep-title"
			checked={settings.lockOnSleep}
			onchange={(checked) => void settings.update({ lockOnSleep: checked })}
		/>
	</SettingsRow>
	<SettingsRow id="sec-lock" title={m.settings_lock_row_title()}>
		<Button
			type="button"
			variant="outline"
			disabled={!appLock.canLock}
			onclick={() => void appLock.lock()}>{m.settings_lock_now()}</Button
		>
	</SettingsRow>
</SettingsWell>
