<script lang="ts">
	import type { Attachment } from 'svelte/attachments';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Label } from '#lib/components/ui/label/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import PassphraseInput from '#lib/shared/ui/passphrase-input.svelte';
	import type { AppLock } from '#lib/shared/app/app-lock.svelte.ts';

	let { appLock }: { appLock: AppLock } = $props();

	let dialogEl = $state<HTMLDialogElement | null>(null);
	let passwordInput = $state<HTMLInputElement | null>(null);

	const failureCopy = $derived(
		appLock.failure === 'required'
			? m.boot_error_required()
			: appLock.failure === 'wrong'
				? m.boot_error_wrong()
				: appLock.failure === 'failed'
					? m.boot_error_failed()
					: appLock.touchIdFailure === 'cancelled'
						? m.app_lock_touch_id_cancelled()
						: appLock.touchIdFailure === 'failed'
							? m.app_lock_touch_id_failed()
							: appLock.touchIdFailure === 'lockout'
								? m.app_lock_touch_id_lockout()
								: appLock.touchIdFailure === 'unavailable'
									? m.app_lock_touch_id_unavailable()
									: ''
	);

	const quitBlockedCopy = $derived(
		appLock.quitBlocked === 'quit'
			? m.app_lock_quit_unsaved()
			: appLock.quitBlocked === 'close'
				? m.app_lock_close_unsaved()
				: ''
	);

	/** Keeps the dialog as a direct child of document.body so every sibling (app + portals) can be hidden. */
	const mountOnBody: Attachment<HTMLDialogElement> = (node) => {
		document.body.appendChild(node);
		return () => {
			if (node.open) node.close();
			node.remove();
		};
	};

	$effect(() => {
		const dialog = dialogEl;
		if (!dialog || !appLock.locked) return;

		const previouslyFocused =
			document.activeElement instanceof HTMLElement ? document.activeElement : null;
		const hiddenElements: HTMLElement[] = [];
		const inertElements: HTMLElement[] = [];

		function conceal(element: Element) {
			if (element === dialog || !(element instanceof HTMLElement)) return;
			if (!element.hasAttribute('aria-hidden')) {
				element.setAttribute('aria-hidden', 'true');
				hiddenElements.push(element);
			}
			if (!element.inert) {
				element.inert = true;
				inertElements.push(element);
			}
		}

		for (const child of Array.from(document.body.children)) {
			conceal(child);
		}

		const observer = new MutationObserver((records) => {
			for (const record of records) {
				for (const node of record.addedNodes) {
					if (node instanceof Element) conceal(node);
				}
			}
		});
		observer.observe(document.body, { childList: true });

		if (!dialog.open) {
			dialog.showModal();
		}
		queueMicrotask(() => passwordInput?.focus({ preventScroll: true }));

		const activeDialog = dialog;
		function captureKeydown(event: KeyboardEvent) {
			if (!appLock.locked) return;
			const target = event.target;
			if (target instanceof Node && activeDialog.contains(target)) return;
			event.preventDefault();
			event.stopImmediatePropagation();
			passwordInput?.focus({ preventScroll: true });
		}
		window.addEventListener('keydown', captureKeydown, true);

		return () => {
			window.removeEventListener('keydown', captureKeydown, true);
			observer.disconnect();
			for (const element of hiddenElements) {
				element.removeAttribute('aria-hidden');
			}
			for (const element of inertElements) {
				element.inert = false;
			}
			if (dialog.open) dialog.close();
			if (previouslyFocused && previouslyFocused.isConnected) {
				previouslyFocused.focus({ preventScroll: true });
			}
		};
	});
</script>

<dialog
	bind:this={dialogEl}
	{@attach mountOnBody}
	aria-labelledby="app-lock-title"
	aria-modal="true"
	data-app-lock-cover=""
	data-overlay-kind={appLock.locked ? 'dialog' : undefined}
	oncancel={(event) => event.preventDefault()}
	onkeydown={(event) => {
		if (event.key === 'Escape') {
			event.preventDefault();
		} else if (event.key === 'Tab' && dialogEl) {
			const focusable = Array.from(
				dialogEl.querySelectorAll<HTMLElement>(
					'button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])'
				)
			);
			if (focusable.length > 0) {
				const first = focusable[0];
				const last = focusable[focusable.length - 1];
				const active = document.activeElement;
				if (event.shiftKey && (active === first || !dialogEl.contains(active))) {
					event.preventDefault();
					last.focus({ preventScroll: true });
				} else if (!event.shiftKey && (active === last || !dialogEl.contains(active))) {
					event.preventDefault();
					first.focus({ preventScroll: true });
				}
			}
		}
		event.stopPropagation();
	}}
	class="lock-cover pointer-events-auto fixed inset-0 m-0 h-dvh max-h-none w-full max-w-none overflow-y-auto overscroll-contain border-0 bg-page p-0 text-ink"
>
	{#if appLock.locked}
		<div class="lock-inner flex min-h-dvh items-start justify-center px-5 pb-8">
			<div class="grid w-full max-w-md min-w-0 gap-5">
				<header class="flex items-center justify-between gap-4">
					<p class="wordmark text-ink">{m.app_name()}</p>
				</header>
				<hr class="border-rule" />
				<h1
					id="app-lock-title"
					class="min-h-[2.6em] text-2xl leading-[1.3] font-semibold tracking-headline"
				>
					{m.boot_unlock_title()}
				</h1>
				<form
					autocomplete="off"
					class="grid min-w-0 gap-4"
					onsubmit={async (event) => {
						event.preventDefault();
						const unlocked = await appLock.unlock();
						if (!unlocked) passwordInput?.focus({ preventScroll: true });
					}}
				>
					<div class="grid gap-2">
						<Label class="field-label" for="app-lock-passphrase">{m.boot_passphrase()}</Label>
						<PassphraseInput
							id="app-lock-passphrase"
							showLabel={m.passphrase_show()}
							bind:ref={passwordInput}
							bind:value={appLock.passphrase}
							disabled={appLock.busy}
							aria-invalid={appLock.failure !== null}
							aria-describedby={failureCopy ? 'app-lock-error' : undefined}
						/>
					</div>
					<div class="min-h-10">
						{#if failureCopy}
							<p id="app-lock-error" role="alert" class="text-sm font-medium text-state-error">
								{failureCopy}
							</p>
						{:else if quitBlockedCopy}
							<p role="status" class="text-sm font-medium text-ink-2">
								{quitBlockedCopy}
							</p>
						{/if}
					</div>
					<div class="grid gap-2">
						<Button type="submit" disabled={appLock.busy} tapTarget="regular" class="w-full">
							{appLock.busy ? m.boot_opening() : m.boot_unlock_action()}
						</Button>
						{#if appLock.showTouchId}
							<Button
								type="button"
								variant="outline"
								disabled={appLock.busy}
								tapTarget="regular"
								class="w-full"
								onclick={async () => {
									const unlocked = await appLock.unlockWithTouchId();
									if (!unlocked) passwordInput?.focus({ preventScroll: true });
								}}
							>
								{m.app_lock_touch_id_button()}
							</Button>
						{/if}
					</div>
				</form>
			</div>
		</div>
	{/if}
</dialog>

<style>
	.lock-cover:not([open]) {
		display: none;
	}
	.lock-cover::backdrop {
		background: var(--color-page);
	}
	.lock-inner {
		padding-top: clamp(1.5rem, calc(50dvh - 18rem), 12rem);
	}
</style>
