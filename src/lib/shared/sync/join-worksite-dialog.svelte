<script lang="ts">
	import SafetyNumber from './safety-number.svelte';
	import { getContext, onDestroy, onMount, untrack } from 'svelte';
	import Check from '@lucide/svelte/icons/check';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Badge } from '#lib/components/ui/badge/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { type JoinStep } from './join-progress.svelte.ts';
	import { joinDialogHostKey, type JoinDialogHost } from './join-dialog-host.svelte.ts';
	import { createSyncControls } from './sync-controls.svelte.ts';

	let {
		open = $bindable(false),
		replace = false,
		sessionId,
		onOpenChange,
		onjoined
	}: {
		open?: boolean;
		replace?: boolean;
		sessionId?: number;
		onOpenChange?: (open: boolean) => void;
		onjoined?: (id: string) => void | Promise<void>;
	} = $props();

	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const joinHost = getContext<JoinDialogHost | undefined>(joinDialogHostKey);
	const progress = sync.joinProgress;
	let activeRunToken = 0;
	let destroyed = false;

	function isSessionActive(token: number): boolean {
		if (destroyed || !open || !progress.isCurrentRun(token)) return false;
		if (sessionId !== undefined && joinHost && !joinHost.isCurrent(sessionId)) return false;
		return true;
	}

	async function activateTarget(id: string, token = activeRunToken) {
		if (!isSessionActive(token)) return;
		await sync.activateWorksite(id);
		if (!isSessionActive(token)) return;
		await onjoined?.(id);
		if (!isSessionActive(token)) return;
		progress.confirmLoaded(sync.activeWorksiteId(), sync.loadedWorksiteId(), token);
	}

	const form = createSyncControls({
		account: () => sync.readAccount(),
		action: (command) => sync.runAction(command),
		reload: sync.load,
		activate: (id) => activateTarget(id, activeRunToken),
		onJoinAccepted: async (id) => {
			const token = activeRunToken;
			if (!isSessionActive(token)) return;
			inviteInput = '';
			await progress.enterOpen(id, (targetId) => activateTarget(targetId, token), token);
		}
	});
	onMount(form.start);
	onDestroy(() => {
		destroyed = true;
		inviteInput = '';
		form.clearJoinState();
	});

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

	const steps = $derived<{ id: JoinStep; label: string }[]>([
		{ id: 'invitation', label: m.sync_join_step_invitation() },
		{ id: 'approval', label: m.sync_join_step_approval() },
		{ id: 'open', label: m.sync_join_step_open() },
		{ id: 'done', label: m.sync_join_step_done() }
	]);
	const currentStep = $derived<JoinStep>(
		progress.step === 'open' || progress.step === 'done'
			? progress.step
			: pending
				? 'approval'
				: 'invitation'
	);
	const activeStepIndex = $derived(steps.findIndex((entry) => entry.id === currentStep));

	$effect(() => {
		if (!open || currentStep !== 'invitation') return;
		void form.inspect(inviteInput);
	});

	$effect(() => {
		if (!open || progress.step !== 'open') return;
		if (progress.activating) return;
		const token = activeRunToken;
		const activeId = sync.activeWorksiteId();
		const loadedId = sync.loadedWorksiteId();
		untrack(() => {
			if (!isSessionActive(token)) return;
			progress.confirmLoaded(activeId, loadedId, token);
		});
	});

	$effect(() => {
		if (open && !wasOpen) {
			wasOpen = true;
			activeRunToken = progress.nextRunId();
			untrack(() => {
				void sync.load();
			});
		} else if (!open && wasOpen) {
			wasOpen = false;
			inviteInput = '';
			confirmReplace = false;
			form.clearJoinState();
		}
	});

	async function submitJoin() {
		if (!canSubmit || !preview) return;
		const token = activeRunToken;
		if (!isSessionActive(token)) return;
		await form.run({ action: 'join', ticket: trimmed, replace, consent: preview.mode });
		if (!isSessionActive(token)) return;
		if (form.submitted) {
			progress.enterApproval(token);
		}
	}

	async function checkApproval() {
		if (form.busy) return;
		const token = activeRunToken;
		if (!isSessionActive(token)) return;
		await form.run({
			action: 'join',
			ticket: form.submitted,
			replace,
			consent: form.submittedMode
		});
		if (!isSessionActive(token)) return;
		if (form.submitted) {
			progress.enterApproval(token);
		}
	}

	async function executeJoin() {
		const token = activeRunToken;
		if (!isSessionActive(token)) return;
		if (needsDropboxLink) {
			await form.linkAndJoin(trimmed, replace);
			if (!isSessionActive(token)) return;
			if (form.submitted) {
				progress.enterApproval(token);
			}
		} else {
			await submitJoin();
		}
	}

	async function primary() {
		if (!isSessionActive(activeRunToken)) return;
		if (replace && !confirmReplace) {
			confirmReplace = true;
			return;
		}
		await executeJoin();
	}

	async function retryOpening() {
		const token = activeRunToken;
		if (!isSessionActive(token)) return;
		await progress.retryOpen((targetId) => activateTarget(targetId, token), token);
	}
</script>

<Dialog.Root
	bind:open
	onOpenChange={(next) => {
		onOpenChange?.(next);
	}}
>
	<Dialog.Content class="grid max-h-[90dvh] gap-0 overflow-hidden p-0 sm:max-w-lg">
		<Dialog.Header class="shrink-0 gap-3 px-6 pe-12 pt-6 pb-3">
			<div class="grid gap-1">
				<Dialog.Title>{m.sync_join_title()}</Dialog.Title>
				<Dialog.Description>{m.sync_paste()}</Dialog.Description>
			</div>
			<ol class="flex flex-wrap items-center gap-2 text-xs" aria-label={m.sync_join_title()}>
				{#each steps as step, index (step.id)}
					{@const active = step.id === currentStep}
					{@const completed = index < activeStepIndex}
					<li
						class="inline-flex items-center gap-1.5 rounded-control px-2 py-1 font-medium"
						class:bg-inset={active}
						class:text-ink={active}
						class:text-ink-3={!active && !completed}
						class:text-state-success={completed}
						aria-current={active ? 'step' : undefined}
						data-join-step={step.id}
					>
						{#if completed}
							<Check class="size-3.5 shrink-0" aria-hidden="true" />
						{/if}
						<span>{step.label}</span>
						{#if completed}
							<span class="sr-only"> — {m.sync_join_step_done()}</span>
						{/if}
					</li>
				{/each}
			</ol>
		</Dialog.Header>
		<p class="sr-only" role="status" aria-live="polite" aria-atomic="true">
			{currentStep === 'open'
				? progress.activationFailed
					? m.sync_error()
					: m.sync_join_step_open()
				: currentStep === 'done'
					? m.sync_join_opened()
					: pending
						? m.sync_request_sent()
						: ''}
		</p>
		{#key currentStep}
			<div class="join-stage grid min-h-0 gap-4 overflow-y-auto px-6 py-1">
				{#if currentStep === 'open'}
					<div class="grid gap-2 rounded-control border border-rule bg-inset p-4">
						<p class="text-sm font-medium">{m.sync_join_step_open()}</p>
						{#if progress.activationFailed}
							<p class="text-sm text-state-error" role="alert">{m.sync_error()}</p>
						{:else}
							<p class="text-sm text-ink-3">{m.sync_working()}</p>
						{/if}
					</div>
				{:else if currentStep === 'done'}
					<div class="grid gap-2 rounded-control border border-rule bg-inset p-4">
						<p class="text-sm font-medium text-state-success">{m.sync_join_opened()}</p>
						<p class="text-sm text-ink-3" data-join-delivery-status>{sync.label}</p>
					</div>
				{:else}
					<div class="grid gap-2">
						<Input
							aria-label={m.sync_paste()}
							aria-invalid={Boolean(form.error || preview?.expired) || undefined}
							aria-describedby={form.error
								? 'sync-join-error'
								: preview?.expired
									? 'sync-join-expired'
									: undefined}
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
									<SafetyNumber value={form.safetyNumber} />
									<p class="text-sm text-ink-3">{m.sync_safety_compare()}</p>
								</div>
							{/if}
						</div>
					{:else if preview}
						<div
							class="grid gap-2 rounded-control border border-rule bg-inset p-4"
							data-invite-preview
						>
							<div class="flex flex-wrap items-center justify-between gap-2">
								<strong class="text-base wrap-anywhere">{preview.worksiteName}</strong>
								<Badge variant="secondary">
									{preview.mode === 'always_available_dropbox' ? m.sync_dropbox() : m.sync_direct()}
								</Badge>
							</div>
							<p class="text-sm wrap-anywhere text-ink-2">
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
								<p id="sync-join-expired" class="text-sm font-medium text-state-error" role="alert">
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
						<p id="sync-join-error" class="text-sm text-state-error" role="alert">{form.error}</p>
					{/if}
				{/if}
			</div>
		{/key}
		<Dialog.Footer class="shrink-0 border-t border-rule px-6 py-4">
			{#if currentStep === 'open'}
				{#if progress.activationFailed}
					<Button
						tapTarget="wideCompact"
						disabled={progress.activating}
						onclick={() => void retryOpening()}
					>
						{m.sync_join_retry_open()}
					</Button>
				{:else}
					<Button tapTarget="wideCompact" disabled>{m.sync_working()}</Button>
				{/if}
			{:else if currentStep === 'done'}
				<Button
					tapTarget="wideCompact"
					onclick={() => {
						open = false;
						onOpenChange?.(false);
					}}
				>
					{m.sync_join_step_done()}
				</Button>
			{:else if pending}
				<Button tapTarget="wideCompact" disabled={form.busy} onclick={() => void checkApproval()}>
					{form.busy ? m.sync_working() : m.sync_check()}
				</Button>
			{:else}
				<Button
					tapTarget="wideCompact"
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
		</Dialog.Footer>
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
				}}
			>
				{m.sync_replace()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<style>
	.join-stage {
		animation: join-stage var(--motion-fast) var(--ease-out);
	}
	@media (prefers-reduced-motion: reduce) {
		:global(html:not([data-motion='full'])) .join-stage {
			animation: none;
		}
	}
	@keyframes join-stage {
		from {
			opacity: 0.5;
			translate: 0 4px;
		}
	}
</style>
