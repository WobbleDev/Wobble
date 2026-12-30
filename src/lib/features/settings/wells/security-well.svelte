<script lang="ts">
	import { getContext, onMount, tick } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Label } from '#lib/components/ui/label/index.ts';
	import {
		disableTouchIdLaunch,
		enableTouchIdLaunch,
		isTouchIdAvailable,
		isTouchIdLaunchAvailable,
		isTouchIdLaunchReady,
		verifyTouchId,
		type TouchIdOutcome
	} from '#lib/client/tauri-window.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { appLockContextKey, type AppLock } from '#lib/shared/app/app-lock.svelte.ts';
	import {
		appSettingsContextKey,
		isAutoLockIdlePreference,
		type AppSettingsContext
	} from '#lib/shared/app/app-settings.ts';
	import PassphraseInput from '#lib/shared/ui/passphrase-input.svelte';
	import type { Choice } from '../choice.ts';
	import Picker from '../picker.svelte';
	import SettingsRow from '../settings-row.svelte';
	import SettingsSwitch from '../settings-switch.svelte';
	import SettingsWell from '../settings-well.svelte';

	const appLock = getContext<AppLock>(appLockContextKey);
	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	let touchIdAvailable = $state(false);
	let touchIdBusy = $state(false);
	let touchIdError = $state('');
	let touchIdSwitchChecked = $derived(settings.touchIdUnlock);

	let touchIdLaunchAvailable = $state(false);
	let touchIdLaunchEnabled = $state(false);
	let touchIdLaunchSwitchChecked: boolean = $derived(
		settings.touchIdUnlock && touchIdLaunchEnabled
	);
	let launchDialogOpen = $state(false);
	let launchPassphrase = $state('');
	let launchBusy = $state(false);
	let launchError = $state('');
	let launchInput = $state<HTMLInputElement | null>(null);

	onMount(() => {
		void isTouchIdAvailable().then((available) => {
			touchIdAvailable = available;
		});
		void isTouchIdLaunchAvailable().then((available) => {
			touchIdLaunchAvailable = available;
		});
		void isTouchIdLaunchReady().then((ready) => {
			touchIdLaunchEnabled = ready;
		});
	});

	$effect(() => {
		if (!settings.touchIdUnlock) {
			touchIdLaunchEnabled = false;
			launchDialogOpen = false;
			launchPassphrase = '';
			launchError = '';
		}
	});

	function touchIdOutcomeMessage(outcome: Exclude<TouchIdOutcome, 'unlocked'>): string {
		if (outcome === 'cancelled') return m.settings_touch_id_cancelled();
		if (outcome === 'failed') return m.settings_touch_id_failed();
		if (outcome === 'lockout') return m.settings_touch_id_lockout();
		return m.settings_touch_id_unavailable();
	}

	async function toggleTouchId(checked: boolean): Promise<void> {
		if (touchIdBusy) {
			touchIdSwitchChecked = settings.touchIdUnlock;
			return;
		}
		touchIdError = '';
		if (!checked) {
			touchIdLaunchEnabled = false;
			await settings.update({ touchIdUnlock: false });
			return;
		}
		// Keep the switch visually off until Touch ID actually succeeds.
		touchIdSwitchChecked = false;
		touchIdBusy = true;
		try {
			const outcome = await verifyTouchId(m.settings_touch_id_verify_reason());
			if (outcome === 'unlocked') {
				touchIdSwitchChecked = true;
				await settings.update({ touchIdUnlock: true });
			} else {
				touchIdSwitchChecked = false;
				touchIdError = touchIdOutcomeMessage(outcome);
			}
		} finally {
			touchIdBusy = false;
		}
	}

	async function toggleTouchIdLaunch(checked: boolean): Promise<void> {
		if (launchBusy) {
			touchIdLaunchSwitchChecked = settings.touchIdUnlock && touchIdLaunchEnabled;
			return;
		}
		if (!checked) {
			touchIdLaunchEnabled = false;
			await disableTouchIdLaunch();
			return;
		}
		// Keep the switch off until the passphrase is verified and sealed.
		touchIdLaunchSwitchChecked = false;
		launchPassphrase = '';
		launchError = '';
		launchDialogOpen = true;
		await tick();
		launchInput?.focus({ preventScroll: true });
	}

	async function submitLaunchPassphrase(event: SubmitEvent): Promise<void> {
		event.preventDefault();
		if (launchBusy) return;
		const submitted = launchPassphrase;
		launchPassphrase = '';
		launchError = '';
		if (!submitted.trim() || submitted.includes('\0')) {
			launchError = m.boot_error_required();
			launchInput?.focus({ preventScroll: true });
			return;
		}
		launchBusy = true;
		try {
			const outcome = await enableTouchIdLaunch(submitted);
			if (outcome === 'enabled') {
				touchIdLaunchEnabled = true;
				launchDialogOpen = false;
			} else if (outcome === 'wrongPassphrase') {
				launchError = m.settings_touch_id_launch_wrong();
				launchInput?.focus({ preventScroll: true });
			} else {
				launchError = m.settings_touch_id_launch_unavailable();
			}
		} finally {
			launchBusy = false;
		}
	}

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
	{#if touchIdAvailable}
		<SettingsRow id="sec-touch-id" title={m.settings_touch_id_title()}>
			<SettingsSwitch
				labelledby="sec-touch-id-title"
				bind:checked={touchIdSwitchChecked}
				disabled={touchIdBusy || !appLock.canLock}
				onchange={(checked) => void toggleTouchId(checked)}
			/>
			{#if touchIdError}
				<p role="alert" class="w-full text-sm text-state-error">{touchIdError}</p>
			{/if}
		</SettingsRow>
		{#if touchIdLaunchAvailable && settings.touchIdUnlock}
			<SettingsRow id="sec-touch-id-launch" title={m.settings_touch_id_launch_title()}>
				<SettingsSwitch
					labelledby="sec-touch-id-launch-title"
					bind:checked={touchIdLaunchSwitchChecked}
					disabled={launchBusy || !appLock.canLock}
					onchange={(checked) => void toggleTouchIdLaunch(checked)}
				/>
			</SettingsRow>
		{/if}
	{/if}
	<SettingsRow id="sec-lock" title={m.settings_lock_row_title()}>
		<Button
			type="button"
			variant="outline"
			tapTarget="regular"
			disabled={!appLock.canLock}
			onclick={() => void appLock.lock()}
		>
			{m.settings_lock_now()}
		</Button>
	</SettingsRow>
</SettingsWell>

<Dialog.Root
	bind:open={launchDialogOpen}
	onOpenChange={(open) => {
		if (!open && launchBusy) {
			launchDialogOpen = true;
			return;
		}
		if (!open) {
			launchPassphrase = '';
			launchError = '';
		}
	}}
>
	<Dialog.Content
		class="sm:max-w-md"
		onEscapeKeydown={(event) => {
			if (launchBusy) event.preventDefault();
		}}
		onInteractOutside={(event) => {
			if (launchBusy) event.preventDefault();
		}}
	>
		<Dialog.Header>
			<Dialog.Title>{m.settings_touch_id_launch_dialog_title()}</Dialog.Title>
			<Dialog.Description>{m.settings_touch_id_launch_dialog_body()}</Dialog.Description>
		</Dialog.Header>
		<form
			autocomplete="off"
			class="grid gap-4"
			onsubmit={(event) => void submitLaunchPassphrase(event)}
		>
			<div class="grid gap-2">
				<Label class="field-label" for="touch-id-launch-passphrase">{m.boot_passphrase()}</Label>
				<PassphraseInput
					id="touch-id-launch-passphrase"
					showLabel={m.passphrase_show()}
					bind:ref={launchInput}
					bind:value={launchPassphrase}
					disabled={launchBusy}
					aria-invalid={Boolean(launchError)}
					aria-describedby={launchError ? 'touch-id-launch-error' : undefined}
				/>
			</div>
			{#if launchError}
				<p id="touch-id-launch-error" role="alert" class="text-sm font-medium text-state-error">
					{launchError}
				</p>
			{/if}
			<Dialog.Footer>
				<Button
					type="button"
					variant="outline"
					tapTarget="regular"
					disabled={launchBusy}
					onclick={() => {
						launchDialogOpen = false;
					}}
				>
					{m.settings_touch_id_launch_cancel()}
				</Button>
				<Button type="submit" tapTarget="regular" disabled={launchBusy}>
					{m.settings_touch_id_launch_confirm()}
				</Button>
			</Dialog.Footer>
		</form>
	</Dialog.Content>
</Dialog.Root>
