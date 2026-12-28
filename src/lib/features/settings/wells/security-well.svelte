<script lang="ts">
	import { getContext } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { appLockContextKey, type AppLock } from '#lib/shared/app/app-lock.svelte.ts';
	import SettingsRow from '../settings-row.svelte';
	import SettingsWell from '../settings-well.svelte';

	const appLock = getContext<AppLock>(appLockContextKey);
</script>

<SettingsWell id="security" title={m.settings_security_title()}>
	<SettingsRow id="sec-lock" title={m.settings_lock_row_title()}>
		<Button
			type="button"
			variant="outline"
			disabled={!appLock.canLock}
			onclick={() => void appLock.lock()}>{m.settings_lock_now()}</Button
		>
	</SettingsRow>
</SettingsWell>
