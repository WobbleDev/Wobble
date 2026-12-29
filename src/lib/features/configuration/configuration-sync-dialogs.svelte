<script lang="ts">
	import Check from '@lucide/svelte/icons/check';
	import Copy from '@lucide/svelte/icons/copy';
	import * as AlertDialog from '#lib/components/ui/alert-dialog/index.ts';
	import * as Dialog from '#lib/components/ui/dialog/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import type { SyncConflictBranch } from '#lib/client/generated/SyncConflictBranch.ts';
	import type { SyncPeer } from '#lib/client/generated/SyncPeer.ts';
	import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { qrSvg } from './qr-svg.ts';
	import RecoveryComparison from './recovery-comparison.svelte';

	let {
		worksiteName,
		status,
		busy,
		error,
		ticket,
		expiry,
		copied,
		remaining,
		onCopyTicket,
		inviteOpen = $bindable(false),
		inviteTarget = $bindable(''),
		onCreateInvite,
		adoptionOpen,
		adoptionBranch,
		adoptionFresh,
		onCloseAdoption,
		onConfirmAdoption,
		turnOffOpen = $bindable(false),
		onConfirmTurnOff,
		revoking,
		revokeTyped = $bindable(''),
		revokeArmed,
		onCloseRevoke,
		onConfirmRevoke
	}: {
		worksiteName: string;
		status: SyncStatus | undefined;
		busy: boolean;
		error: string;
		ticket: string;
		expiry: number;
		copied: boolean;
		remaining: (expiry: number) => string;
		onCopyTicket: () => void | Promise<void>;
		inviteOpen?: boolean;
		inviteTarget?: string;
		onCreateInvite: () => void | Promise<void>;
		adoptionOpen: boolean;
		adoptionBranch: SyncConflictBranch | undefined;
		adoptionFresh: boolean;
		onCloseAdoption: () => void;
		onConfirmAdoption: () => void | Promise<void>;
		turnOffOpen?: boolean;
		onConfirmTurnOff: () => void;
		revoking: SyncPeer | null;
		revokeTyped?: string;
		revokeArmed: boolean;
		onCloseRevoke: () => void;
		onConfirmRevoke: () => void | Promise<void>;
	} = $props();

	const qrMarkup = $derived(ticket ? qrSvg(ticket, { label: m.sync_qr_aria(), border: 4 }) : '');
</script>

<Dialog.Root bind:open={inviteOpen}>
	<Dialog.Content class="max-h-[85vh] overflow-y-auto sm:max-w-lg">
		<Dialog.Header>
			<Dialog.Title>{m.sync_invite_dialog_title()}</Dialog.Title>
			<Dialog.Description>
				{status?.mode === 'direct_arti' ? m.sync_direct_both_open() : m.sync_privacy()}
			</Dialog.Description>
		</Dialog.Header>
		<div class="grid gap-4">
			{#if !ticket}
				{#if status?.mode === 'always_available_dropbox'}
					<div class="grid gap-2">
						<label class="field-label" for="sync-invite-target">{m.sync_email()}</label>
						<Input
							id="sync-invite-target"
							type="email"
							placeholder={m.sync_email()}
							bind:value={inviteTarget}
							disabled={busy}
						/>
						<p class="text-xs text-ink-3">{m.sync_email_hint()}</p>
					</div>
					<Button disabled={busy || !inviteTarget.trim()} onclick={() => void onCreateInvite()}>
						{busy ? m.sync_working() : m.sync_create()}
					</Button>
				{:else}
					<p class="text-sm text-ink-2">{m.sync_direct_both_open()}</p>
					<Button disabled={busy} onclick={() => void onCreateInvite()}>
						{busy ? m.sync_working() : m.sync_create()}
					</Button>
				{/if}
			{:else}
				{#if qrMarkup}
					<div
						class="mx-auto aspect-square w-64 max-w-full rounded-control border border-rule bg-white p-3 [&_svg]:h-auto [&_svg]:w-full"
						data-invite-qr
					>
						<!-- eslint-disable-next-line svelte/no-at-html-tags -- trusted SVG generated from the invite ticket -->
						{@html qrMarkup}
					</div>
				{/if}
				<p class="text-center text-sm font-medium text-ink-2 tabular-nums">
					{remaining(expiry)}
				</p>
				<div class="flex items-center gap-2">
					<Input
						class="min-w-0 flex-1 font-mono text-xs"
						readonly
						value={ticket}
						aria-label={m.sync_code()}
						onclick={(event) => event.currentTarget.select()}
					/>
					<Button class="min-w-24" variant="outline" onclick={() => void onCopyTicket()}>
						<span class="inline-grid size-4 shrink-0 place-items-center" aria-hidden="true">
							{#if copied}
								<Check class="size-4 text-state-success" />
							{:else}
								<Copy class="size-4" />
							{/if}
						</span>
						<span>{m.sync_copy()}</span>
						<span class="sr-only" role="status" aria-live="polite">
							{copied ? m.sync_copied() : ''}
						</span>
					</Button>
				</div>
				{#if status?.mode === 'direct_arti'}
					<p class="text-sm text-ink-3">{m.sync_direct_both_open()}</p>
				{/if}
			{/if}
			{#if error}
				<p class="text-sm text-state-error" role="alert">{error}</p>
			{/if}
		</div>
	</Dialog.Content>
</Dialog.Root>

<AlertDialog.Root
	open={adoptionOpen}
	onOpenChange={(open) => {
		if (!open) onCloseAdoption();
	}}
>
	<AlertDialog.Content class="sm:max-w-2xl">
		<AlertDialog.Header>
			<AlertDialog.Title>{m.sync_branch()}</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_resume_confirm()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if adoptionBranch}
			<RecoveryComparison {worksiteName} {status} branch={adoptionBranch} />
		{/if}
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				disabled={!adoptionFresh || busy}
				onclick={() => void onConfirmAdoption()}
			>
				{m.sync_branch()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root bind:open={turnOffOpen}>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>{m.sync_turn_off()}</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_turn_off_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action onclick={onConfirmTurnOff}>{m.sync_turn_off()}</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>

<AlertDialog.Root
	open={revoking !== null}
	onOpenChange={(open) => {
		if (!open) onCloseRevoke();
	}}
>
	<AlertDialog.Content>
		<AlertDialog.Header>
			<AlertDialog.Title>
				{m.sync_revoke_title({ name: revoking?.deviceName ?? '' })}
			</AlertDialog.Title>
			<AlertDialog.Description>{m.sync_revoke_body()}</AlertDialog.Description>
		</AlertDialog.Header>
		{#if revoking}
			<div class="grid gap-2">
				<Field.FieldLabel for="sync-revoke-confirm" class="field-label">
					{m.sync_revoke_type({ name: revoking.deviceName })}
				</Field.FieldLabel>
				<Input
					id="sync-revoke-confirm"
					bind:value={revokeTyped}
					autocomplete="off"
					spellcheck={false}
				/>
			</div>
		{/if}
		<AlertDialog.Footer>
			<AlertDialog.Cancel>{m.common_cancel()}</AlertDialog.Cancel>
			<AlertDialog.Action
				variant="destructive"
				class="bg-state-error text-on-action hover:bg-state-error/90"
				disabled={!revokeArmed || busy}
				onclick={() => void onConfirmRevoke()}
			>
				{m.sync_revoke()}
			</AlertDialog.Action>
		</AlertDialog.Footer>
	</AlertDialog.Content>
</AlertDialog.Root>
