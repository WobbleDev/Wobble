<script lang="ts">
	import CheckIcon from '@lucide/svelte/icons/check';
	import { onMount, untrack } from 'svelte';
	import { invalidateAll } from '$app/navigation';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Label } from '#lib/components/ui/label/index.ts';
	import { core } from '#lib/client/generated/core.ts';
	import type { BootStatus } from '#lib/client/generated/BootStatus.ts';
	import { isTouchIdLaunchReady, unlockAtLaunchWithTouchId } from '#lib/client/tauri-window.ts';
	import { copyText } from '#lib/shared/text/clipboard.ts';
	import FileReceipt from '#lib/features/settings/file-receipt.svelte';
	import { applyAppLocale, appliedLocale, type AppLocale } from '#lib/i18n/locale.ts';
	import { m } from '#lib/paraglide/messages.js';
	import PassphraseInput from '#lib/shared/ui/passphrase-input.svelte';
	import { createStartupRecovery } from '#lib/shell/startup-recovery.svelte.ts';
	import { createBootForm } from './boot-form.svelte.ts';
	import { version } from '../../../../package.json';

	let { status }: { status: BootStatus } = $props();
	let shownLocale = $state(appliedLocale());
	let passwordInput = $state<HTMLInputElement | null>(null);
	let confirmInput = $state<HTMLInputElement | null>(null);
	let touchIdReady = $state(false);
	const form = createBootForm(
		untrack(() => status),
		{
			create: (passphrase, confirm) => core.createData({ passphrase, confirm }),
			unlock: (passphrase, confirm) =>
				core.unlock({ passphrase, ...(confirm === undefined ? {} : { confirm }) }),
			unlockApp: (passphrase) => core.unlockApp({ passphrase }),
			touchIdUnlock: () => unlockAtLaunchWithTouchId<BootStatus>(m.app_lock_touch_id_reason()),
			refresh: () => core.bootStatus(null),
			opened: invalidateAll
		}
	);
	const recovery = createStartupRecovery({
		reload: () => window.location.reload(),
		copy: copyText
	});
	$effect(() => form.sync(status));
	const newCredential = $derived(
		form.status.state === 'locked' && (form.status.firstRun || form.status.legacyPlaintext)
	);
	const copy = $derived.by(() => {
		void shownLocale;
		return {
			recoveryArtifact: m.boot_recovery_artifact(),
			conversionDone: m.boot_conversion_done(),
			database: m.boot_database_copy(),
			recoveryCopy: m.boot_recovery_copy(),
			continue: m.boot_continue(),
			language: m.boot_language(),
			title:
				form.status.state === 'locked' && form.status.legacyPlaintext
					? m.boot_convert_title()
					: newCredential
						? m.boot_create_title()
						: m.boot_unlock_title(),
			action: form.busy
				? newCredential
					? m.boot_encrypting()
					: m.boot_opening()
				: form.status.state === 'locked' && form.status.legacyPlaintext
					? m.boot_convert_action()
					: newCredential
						? m.boot_create_action()
						: m.boot_unlock_action(),
			passphrase: m.boot_passphrase(),
			confirm: m.boot_confirm(),
			matches: m.boot_matches(),
			differs: m.boot_not_matching(),
			showPassphrase: m.passphrase_show(),
			spacesHint: m.passphrase_spaces_hint(),
			forgot: m.boot_forgot(),
			legacy: m.boot_legacy_remnants(),
			interrupted: m.boot_interrupted(),
			failure:
				form.failure === 'required'
					? m.boot_error_required()
					: form.failure === 'confirm'
						? m.boot_error_confirm()
						: form.failure === 'wrong'
							? m.boot_error_wrong()
							: form.failure === 'recovery'
								? m.boot_error_recovery()
								: form.failure === 'too-old'
									? m.boot_error_too_old()
									: form.failure === 'too-new'
										? m.boot_error_too_new()
										: m.boot_error_failed(),
			touchIdButton: m.app_lock_touch_id_button(),
			touchIdFailure:
				form.touchIdFailure === 'cancelled'
					? m.app_lock_touch_id_cancelled()
					: form.touchIdFailure === 'failed'
						? m.app_lock_touch_id_failed()
						: form.touchIdFailure === 'lockout'
							? m.app_lock_touch_id_lockout()
							: form.touchIdFailure === 'unavailable'
								? m.app_lock_touch_id_unavailable()
								: '',
			recovery: form.status.state === 'open' ? m.error_start_title() : m.boot_recovery_failed(),
			loadBody: m.error_start_body(),
			retry: m.error_start_retry(),
			details: m.error_start_details(),
			copy: m.error_start_copy(),
			copied: m.error_start_copied(),
			copyFailed: m.error_start_copy_failed(),
			diagnostic:
				m.error_start_diagnostic({ version, status: '500' }) +
				(form.status.state === 'open' ? '\ndataset_load_failed' : '\ndatabase_recovery_required')
		};
	});
	const hasBootError = $derived(
		Boolean(
			(form.failure && !(form.failure === 'confirm' && form.confirm)) ||
			copy.touchIdFailure ||
			(newCredential && form.confirm && form.passphrase.trim())
		)
	);
	function language(locale: AppLocale) {
		applyAppLocale(locale);
		shownLocale = locale;
	}
	onMount(() => {
		passwordInput?.focus({ preventScroll: true });
		if (
			form.status.state === 'locked' &&
			!form.status.firstRun &&
			!form.status.legacyPlaintext &&
			!form.status.appLocked
		) {
			void isTouchIdLaunchReady().then((ready) => {
				touchIdReady = ready;
			});
		}
	});
</script>

<main class="boot flex min-h-dvh items-start justify-center bg-page px-5 pb-8 text-ink">
	<div class="grid w-full max-w-md min-w-0 gap-5">
		<header class="flex flex-wrap items-center justify-between gap-x-4 gap-y-1">
			<p class="wordmark text-ink">{m.app_name()}</p>
			<div role="group" aria-label={copy.language} class="flex flex-wrap justify-end gap-1">
				<Button
					type="button"
					variant="ghost"
					size="sm"
					lang="en"
					class={`min-h-tap md:min-h-9 ${shownLocale === 'en' ? 'underline underline-offset-4' : ''}`}
					aria-pressed={shownLocale === 'en'}
					onclick={() => language('en')}
				>
					English
				</Button>
				<Button
					type="button"
					variant="ghost"
					size="sm"
					lang="es-419"
					class={`min-h-tap md:min-h-9 ${shownLocale === 'es-419' ? 'underline underline-offset-4' : ''}`}
					aria-pressed={shownLocale === 'es-419'}
					onclick={() => language('es-419')}
				>
					Español
				</Button>
			</div>
		</header>
		<hr class="border-rule" />
		{#if form.status.state === 'open' && form.busy}
			<p role="status" class="text-sm">{copy.action}</p>
		{:else if form.status.state === 'open' && form.status.conversion && !form.failure}
			<h1
				class="flex min-h-[2.6em] items-start gap-2 text-2xl leading-[1.3] font-semibold tracking-headline"
			>
				<CheckIcon class="mt-0.5 size-6 shrink-0 text-state-success" />{copy.conversionDone}
			</h1>
			<div class="boot-fields grid gap-5">
				<p class="text-sm text-ink-2">{copy.legacy}</p>
				<div class="grid gap-2">
					<h2 class="text-sm font-semibold">{copy.database}</h2>
					<FileReceipt path={form.status.conversion.databasePath} />
				</div>
				<div class="grid gap-2">
					<h2 class="text-sm font-semibold">{copy.recoveryCopy}</h2>
					<FileReceipt path={form.status.conversion.recoveryPath} />
				</div>
				<Button type="button" tapTarget="regular" onclick={() => void form.continueOpen()}>
					{copy.continue}
				</Button>
			</div>
		{:else if form.status.state !== 'locked'}
			<h1 class="min-h-[2.6em] text-2xl leading-[1.3] font-semibold tracking-headline">
				{copy.recovery}
			</h1>
			<div class="boot-fields grid min-w-0 gap-5">
				{#if form.status.state === 'open'}<p role="alert" class="text-sm text-ink-2">
						{copy.loadBody}
					</p>{/if}
				<Button
					type="button"
					tapTarget="regular"
					class="justify-self-start"
					onclick={() => recovery.retry()}
				>
					{copy.retry}
				</Button>
				<details class="min-w-0 rounded-control bg-inset px-3 pb-2">
					<summary class="min-h-tap cursor-pointer py-3 text-sm text-ink-2">{copy.details}</summary>
					<pre
						data-selectable
						class="prose-value max-h-[30dvh] overflow-y-auto py-3 font-mono text-xs leading-relaxed break-all whitespace-pre-wrap text-ink-2">{copy.diagnostic}</pre>
					<Button
						type="button"
						tapTarget="regular"
						variant="outline"
						onclick={() => void recovery.copy(copy.diagnostic)}
					>
						{copy.copy}
					</Button>
					{#if recovery.copyState === 'copied'}<p role="status" class="mt-3 text-sm">
							{copy.copied}
						</p>{/if}
					{#if recovery.copyState === 'failed'}<p
							role="alert"
							class="mt-3 text-sm text-state-error"
						>
							{copy.copyFailed}
						</p>{/if}
				</details>
				{#if form.status.state === 'failed' && form.status.recoveryPath}<div class="grid gap-2">
						<h2 class="text-sm font-semibold">{copy.recoveryArtifact}</h2>
						<FileReceipt path={form.status.recoveryPath} />
					</div>{/if}
				{#if form.recoveryPath}<div class="grid gap-2">
						<h2 class="text-sm font-semibold">{copy.recoveryCopy}</h2>
						<FileReceipt path={form.recoveryPath} />
					</div>{/if}
			</div>
		{:else}
			<h1 class="min-h-[2.6em] text-2xl leading-[1.3] font-semibold tracking-headline">
				{copy.title}
			</h1>
			<form
				autocomplete="off"
				class="boot-fields grid min-w-0 gap-4"
				onsubmit={async (event) => {
					event.preventDefault();
					await form.submit();
					if (form.failure === 'confirm') confirmInput?.focus();
					else if (form.failure) passwordInput?.focus();
				}}
			>
				<div class="grid gap-2">
					<Label class="field-label" for="boot-passphrase">{copy.passphrase}</Label>
					<PassphraseInput
						id="boot-passphrase"
						showLabel={copy.showPassphrase}
						bind:ref={passwordInput}
						bind:value={form.passphrase}
						disabled={form.busy}
						aria-invalid={form.failure !== null &&
							!['confirm', 'too-old', 'too-new'].includes(form.failure)}
						aria-describedby={`boot-consequence${newCredential ? ' boot-spaces' : ''}${hasBootError ? ' boot-error' : ''}`}
					/>
					{#if newCredential}<p id="boot-spaces" class="text-sm text-ink-2">
							{copy.spacesHint}
						</p>{/if}
				</div>
				{#if newCredential}<div class="grid gap-2">
						<Label class="field-label" for="boot-confirm">{copy.confirm}</Label>
						<PassphraseInput
							id="boot-confirm"
							showLabel={copy.showPassphrase}
							bind:ref={confirmInput}
							bind:value={form.confirm}
							disabled={form.busy}
							aria-invalid={form.failure === 'confirm' && !form.confirm}
							aria-describedby={form.failure === 'confirm' ? 'boot-error' : undefined}
						/>
					</div>{/if}
				<p
					id="boot-consequence"
					class="border-s-2 border-rule-strong ps-3 text-sm leading-relaxed text-ink-2"
				>
					{copy.forgot}
				</p>
				{#if form.status.state === 'locked' && form.status.legacyPlaintext}<p
						class="text-sm text-ink-2"
					>
						{copy.legacy}
					</p>{/if}
				{#if form.status.state === 'locked' && form.status.markerPending}<p
						role="status"
						class="text-sm text-ink-2"
					>
						{copy.interrupted}
					</p>{/if}
				<div class="min-h-10">
					{#if form.failure && !(form.failure === 'confirm' && form.confirm)}
						<p id="boot-error" role="alert" class="text-sm font-medium text-state-error">
							{copy.failure}
						</p>
					{:else if copy.touchIdFailure}
						<p id="boot-error" role="alert" class="text-sm font-medium text-state-error">
							{copy.touchIdFailure}
						</p>
					{:else if newCredential && form.confirm && form.passphrase.trim()}
						<p
							class="flex items-center gap-1.5 text-sm font-medium text-ink-2"
							role="status"
							id="boot-error"
						>
							{#if form.confirm === form.passphrase}
								<CheckIcon class="size-4 text-state-success" />{copy.matches}
							{:else if !form.passphrase.startsWith(form.confirm)}
								{copy.differs}
							{/if}
						</p>
					{/if}
				</div>
				{#if form.recoveryPath}<div class="grid gap-2">
						<h2 class="text-sm font-semibold">{copy.recoveryCopy}</h2>
						<FileReceipt path={form.recoveryPath} />
					</div>{/if}
				<div class="grid gap-2">
					<Button type="submit" disabled={form.busy} tapTarget="regular" class="w-full">
						{copy.action}
					</Button>
					{#if touchIdReady && !newCredential && !form.status.appLocked}
						<Button
							type="button"
							variant="outline"
							disabled={form.busy}
							tapTarget="regular"
							class="w-full"
							onclick={async () => {
								const ok = await form.unlockWithTouchId();
								if (!ok) {
									touchIdReady = await isTouchIdLaunchReady();
									passwordInput?.focus({ preventScroll: true });
								}
							}}
						>
							{copy.touchIdButton}
						</Button>
					{/if}
				</div>
			</form>
		{/if}
	</div>
</main>

<style>
	.boot {
		padding-top: clamp(1.5rem, calc(50dvh - 18rem), 12rem);
	}
	.boot-fields {
		animation: credential-enter var(--motion-fast) var(--ease-out);
	}
	@keyframes credential-enter {
		from {
			opacity: 0;
			translate: 0 4px;
		}
	}
</style>
