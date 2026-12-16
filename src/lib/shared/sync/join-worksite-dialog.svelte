<script lang="ts">
	import { getContext, onMount, untrack } from 'svelte';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { createSyncControls } from './sync-controls.svelte.ts';

	let {
		open = $bindable(false),
		replace = false,
		onjoined
	}: {
		open?: boolean;
		replace?: boolean;
		onjoined?: (id: string) => void | Promise<void>;
	} = $props();

	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const form = createSyncControls({
		account: () => sync.readAccount(),
		action: (command) => sync.runAction(command),
		reload: sync.load,
		activate: async (id) => {
			await sync.activateWorksite(id);
			await onjoined?.(id);
		}
	});
	onMount(form.start);

	let inviteInput = $state('');
	let confirmReplace = $state(false);
	let wasOpen = false;
	const account = $derived(sync.account ?? form.account);
	const trimmed = $derived(inviteInput.trim());
	const pending = $derived(form.submitted !== '' && form.submitted === trimmed);
	const preview = $derived(form.preview && form.inspectedTicket === trimmed ? form.preview : null);
	const needsDropboxLink = $derived(
		preview?.mode === 'always_available_dropbox' && !!account?.configured && !account?.accountId
	);
	const dropboxUnconfigured = $derived(
		preview?.mode === 'always_available_dropbox' && account?.configured === false
	);
	const canSubmit = $derived(trimmed !== '' && preview !== null && !preview.expired && !form.busy);

	$effect(() => {
		if (!open) return;
		void form.inspect(inviteInput);
	});

	$effect(() => {
		if (open && !wasOpen) {
			wasOpen = true;
			untrack(() => {
				void sync.load();
			});
		} else if (!open && wasOpen) {
			wasOpen = false;
			inviteInput = '';
			form.error = '';
			confirmReplace = false;
		}
	});

	async function submitJoin() {
		if (!canSubmit || !preview) return;
		await form.run({ action: 'join', ticket: trimmed, replace, consent: preview.mode });
		if (!form.submitted && !form.error) open = false;
	}

	async function checkApproval() {
		if (form.busy) return;
		await form.run({
			action: 'join',
			ticket: form.submitted,
			replace,
			consent: form.submittedMode
		});
		if (!form.submitted && !form.error) open = false;
	}

	async function executeJoin() {
		if (needsDropboxLink) {
			await form.linkAndJoin(trimmed, replace);
			if (!form.submitted && !form.error) open = false;
		} else {
			await submitJoin();
		}
	}

	async function primary() {
		if (replace && !confirmReplace) {
			confirmReplace = true;
			return;
		}
		await executeJoin();
	}
</script>

<Dialog.Root bind:open>
	<Dialog.Content class="max-h-[85vh] overflow-y-auto sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>{m.sync_join_title()}</Dialog.Title>
			<Dialog.Description>{m.sync_paste()}</Dialog.Description>
		</Dialog.Header>
		<div class="grid gap-4">
			<div class="grid gap-2">
				<Input
					aria-label={m.sync_paste()}
					placeholder="wobble-invite://…"
					autocomplete="off"
					spellcheck={false}
					bind:value={inviteInput}
					disabled={form.busy || pending}
					data-sync-join-input
				/>
			</div>
			{#if pending}
				<div class="grid gap-2 rounded-control border border-rule bg-inset p-4" role="status">
					<p class="text-sm font-medium">{m.sync_request_sent()}</p>
					<p class="text-sm text-ink-3">{m.sync_request_sent_body()}</p>
					{#if form.safetyNumber}
						<div class="grid gap-1">
							<span class="key">{m.sync_safety_number()}</span>
							<output class="num text-2xl font-semibold tracking-title" data-safety-number
								>{form.safetyNumber}</output
							>
							<p class="text-sm text-ink-3">{m.sync_safety_compare()}</p>
						</div>
					{/if}
				</div>
			{:else if preview}
				<div class="grid gap-2 rounded-control border border-rule bg-inset p-4" data-invite-preview>
					<div class="flex flex-wrap items-center justify-between gap-2">
						<strong class="text-base">{preview.worksiteName}</strong>
						<Badge variant="secondary"
							>{preview.mode === 'always_available_dropbox'
								? m.sync_dropbox()
								: m.sync_direct()}</Badge
						>
					</div>
					<p class="text-sm text-ink-2">
						{m.sync_preview_inviter()}: <strong>{preview.inviterName}</strong>
					</p>
					<p class="text-sm text-ink-3">
						{preview.mode === 'always_available_dropbox'
							? m.sync_preview_privacy_dropbox() +
								' ' +
								m.sync_permission() +
								' ' +
								(account?.email ?? account?.accountId ?? '')
							: m.sync_preview_privacy_direct() + ' ' + m.sync_direct_body()}
					</p>
					<p class="text-sm text-ink-2">{form.remaining(preview.expiresAt)}</p>
					{#if preview.expired}
						<p class="text-sm font-medium text-state-error" role="alert">
							{m.sync_preview_expired()}
						</p>
					{/if}
				</div>
			{:else if trimmed.startsWith('wobble-invite://')}
				<p class="text-sm text-ink-3">{m.sync_preview_pending()}</p>
			{/if}
			{#if replace}
				<p class="text-sm font-medium text-state-error">{m.sync_replace_body()}</p>
			{/if}
			{#if dropboxUnconfigured}
				<p class="text-sm text-ink-2">{m.sync_unconfigured()}</p>
			{/if}
			{#if form.error}
				<p class="text-sm text-state-error" role="alert">{form.error}</p>
			{/if}
			{#if pending}
				<Button disabled={form.busy} onclick={() => void checkApproval()}>
					{form.busy ? m.sync_working() : m.sync_check()}
				</Button>
			{:else}
				<Button
					disabled={!canSubmit || dropboxUnconfigured || account === undefined}
					onclick={() => void primary()}
				>
					{form.busy
						? m.sync_working()
						: replace
							? m.sync_replace()
							: needsDropboxLink
								? m.sync_link_and_join()
								: m.sync_submit()}
				</Button>
			{/if}
		</div>
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root bind:open={confirmReplace}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.sync_replace()}</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_replace_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				onclick={() => {
					confirmReplace = false;
					void executeJoin();
				}}>{m.sync_replace()}</AlertDialog.Action
			>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
