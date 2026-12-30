<script lang="ts">
	import RotateCcw from '@lucide/svelte/icons/rotate-ccw';
	import Trash2 from '@lucide/svelte/icons/trash-2';
	import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
	import { getContext, tick } from 'svelte';
	import { storeActiveWorksiteId } from '#lib/client/active-worksite-storage.ts';
	import { core } from '#lib/client/generated/core.ts';
	import { dataErrorCopy, type DataErrorCopy } from '#lib/client/data-api.ts';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { appSettingsContextKey, type AppSettingsContext } from '#lib/shared/app/app-settings.ts';
	import { m } from '#lib/paraglide/messages.js';
	import DataErrorNotice from '../data-error-notice.svelte';
	import FileReceipt from '../file-receipt.svelte';
	import { reloadPage } from '../reload-page.ts';
	import SettingsRow from '../settings-row.svelte';
	import SettingsWell from '../settings-well.svelte';

	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	let resetOpen = $state(false);
	let resetError = $state('');
	let eraseOpen = $state(false);
	let eraseConfirmation = $state('');
	/* The core requires exactly 'erase', so the UI arms on nothing looser. */
	const eraseArmed = $derived(eraseConfirmation === 'erase');

	let erasing = $state(false);
	let eraseError = $state<DataErrorCopy | null>(null);
	let unstripped = $state<string[]>([]);
	let resetAction = $state<HTMLButtonElement | null>(null);
	let resetCancel = $state<HTMLButtonElement | null>(null);
	let eraseCancel = $state<HTMLButtonElement | null>(null);
	let eraseSafetyCopy = $state('');

	/* The app frame shows a failed reset too, but at the top of the page: a dialog that closed
	   would look as if it had worked. It stays open to say so, and to try again. */
	async function resetSettings(): Promise<void> {
		resetError = '';
		await settings.reset();
		if (!settings.saveError) resetOpen = false;
		// Cancelled in the meantime, the app frame alone says so.
		if (!resetOpen) return;
		resetError = settings.saveError;
		// The button lost focus while it was disabled.
		await tick();
		resetAction?.focus();
	}

	/* Erase is live in the browser too: it needs no file picker. The core keeps the schema
	   and the settings, and the browser forgets the Active Worksite along with the data. */
	async function eraseEverything(): Promise<void> {
		erasing = true;
		eraseError = null;
		try {
			const receipt = await core.erase({ confirm: 'erase' });
			unstripped = receipt.unstrippedSafetyCopies ?? [];
			eraseSafetyCopy = receipt.safetyCopyPath;
			storeActiveWorksiteId(null);
		} catch (error) {
			eraseError = dataErrorCopy(error, m.settings_data_error_erase());
		} finally {
			erasing = false;
		}
	}
</script>

<SettingsWell
	id="reset"
	title={m.settings_reset_title()}
	description={m.settings_reset_description()}
>
	<div class="grid gap-6">
		<div>
			<SettingsRow
				id="rst-settings"
				title={m.settings_reset_settings_title()}
				description={m.settings_reset_settings_description()}
			>
				<Button
					type="button"
					variant="outline"
					tapTarget="regular"
					onclick={() => (resetOpen = true)}
				>
					<RotateCcw aria-hidden="true" class="size-4" />
					{m.settings_reset_settings_button()}
				</Button>
			</SettingsRow>
		</div>
		<div>
			<SettingsRow
				id="rst-erase"
				title={m.settings_erase_title()}
				description={m.settings_erase_description()}
			>
				<Button
					type="button"
					variant="destructive"
					tapTarget="regular"
					onclick={() => (eraseOpen = true)}
				>
					<Trash2 aria-hidden="true" class="size-4" />
					{m.settings_erase_button()}
				</Button>
			</SettingsRow>
		</div>
	</div>
</SettingsWell>

<AlertDialog.Root
	bind:open={resetOpen}
	onOpenChange={(open) => {
		if (!open) resetError = '';
	}}
>
	<AlertDialog.Content
		onOpenAutoFocus={(event) => {
			event.preventDefault();
			resetCancel?.focus();
		}}
	>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.settings_reset_dialog_title()}</AlertDialog.Title>
			<AlertDialog.Description>{m.settings_reset_dialog_description()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if resetError}
			<p role="alert" class="text-sm text-state-error">{resetError}</p>
		{/if}
		<AlertDialog.Footer>
			<AlertDialog.Cancel bind:ref={resetCancel}>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				bind:ref={resetAction}
				disabled={settings.saving}
				onclick={() => void resetSettings()}
			>
				{m.settings_reset_dialog_action()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<!-- Erase: the one irreversible action here, so it makes the person say so. -->
<AlertDialog.Root
	bind:open={eraseOpen}
	onOpenChange={(open) => {
		if (!open && erasing) {
			eraseOpen = true;
			return;
		}
		if (!open) {
			eraseConfirmation = '';
			eraseError = null;
			eraseSafetyCopy = '';
		}
	}}
>
	<AlertDialog.Content
		onOpenAutoFocus={(event) => {
			event.preventDefault();
			eraseCancel?.focus();
		}}
		onEscapeKeydown={(event) => {
			if (erasing) event.preventDefault();
		}}
	>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.settings_erase_dialog_title()}</AlertDialog.Title>
			<AlertDialog.Description
				class="rounded-control border-s-2 border-state-error bg-inset px-3 py-2 font-medium text-ink"
			>
				{m.settings_erase_dialog_description()}
			</AlertDialog.Description>
		</AlertDialog.Header>
		{#if eraseSafetyCopy}
			<div class="grid gap-2">
				<p class="text-sm text-ink-2" role="status">{m.settings_erase_safety_copy()}</p>
				<FileReceipt path={eraseSafetyCopy} />
				{#if unstripped.length}
					<p class="text-sm text-state-error" role="alert">{m.sync_unstripped()}</p>
					{#each unstripped as path (path)}<FileReceipt {path} />{/each}
				{/if}
				<Button type="button" tapTarget="regular" onclick={reloadPage}>
					{m.settings_reload()}
				</Button>
			</div>
		{:else}
			<div class="grid gap-2">
				<Field.FieldLabel for="erase-confirmation" class="field-label">
					{m.settings_erase_confirm_label({ token: 'erase' })}
				</Field.FieldLabel>
				<Input
					id="erase-confirmation"
					bind:value={eraseConfirmation}
					autocomplete="off"
					spellcheck={false}
				/>
			</div>
			{#if eraseError}
				<DataErrorNotice error={eraseError} />
			{/if}
			<AlertDialog.Footer>
				<AlertDialog.Cancel bind:ref={eraseCancel}>{m.common_cancel()}</AlertDialog.Cancel>
				<Button
					type="button"
					variant="destructive"
					tapTarget="regular"
					disabled={!eraseArmed || erasing}
					onclick={() => void eraseEverything()}
				>
					<TriangleAlert aria-hidden="true" class="size-4" />
					{erasing ? m.settings_erasing() : m.settings_erase_everything()}
				</Button>
			</AlertDialog.Footer>
		{/if}
	</AlertDialog.Content>
</AlertDialog.Root>
