<script lang="ts">
	import { tick } from 'svelte';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Agitation, Worker } from '#lib/domain-vocabulary.ts';
	import { countValueHolders } from '#lib/shared/workers/worker-population.ts';
	import ListFoldHeading from './list-fold-heading.svelte';
	import OutlineCount from './outline-count.svelte';
	import EditableChip from './editable-chip.svelte';
	import MergeConfirmDialog from './merge-confirm-dialog.svelte';
	import type { ValueTextCheck } from './configuration-draft.ts';
	import { chip, chipFlip } from '#lib/shell/chip-motion.ts';
	import { fold } from '#lib/shell/fold-motion.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';

	type Props = {
		agitations: Agitation[];
		/** The draft's whole list, folded entries included, so holders follow a merge. */
		allAgitations: readonly { id: string; mergedInto?: string }[];
		workers: readonly Worker[];
		newAgitationText?: string;
		error: string;
		saving: boolean;
		onInput: () => void;
		onSubmit: (event: SubmitEvent) => void;
		onRemove: (id: string) => void;
		onRename: (id: string, text: string) => ValueTextCheck;
		onMerge: (foldedId: string, survivorId: string) => void;
	};

	let {
		agitations,
		allAgitations,
		workers,
		newAgitationText = $bindable(''),
		error,
		saving,
		onInput,
		onSubmit,
		onRemove,
		onRename,
		onMerge
	}: Props = $props();

	let open = $state(true);
	const bodyId = $props.id();
	const holders = $derived(countValueHolders(workers, 'agitations', allAgitations));
	let sectionEl = $state<HTMLElement | null>(null);
	let invitationButton = $state<HTMLButtonElement | null>(null);
	let composerInput = $state<HTMLInputElement | null>(null);
	let composerOpen = $state(false);
	let lastCount = 0;

	const showInvitation = $derived(
		agitations.length === 0 && !composerOpen && !newAgitationText && !error
	);

	// Deleting or undoing back to zero returns to the invitation (never auto-opening a folded list).
	$effect(() => {
		const count = agitations.length;
		if (lastCount > 0 && count === 0) {
			composerOpen = false;
		}
		lastCount = count;
	});

	function washChip(id: string) {
		if (reducedMotion()) return;
		void tick().then(() => {
			const el = sectionEl?.querySelector<HTMLElement>(`[data-chip-id="${id}"]`);
			if (!el) return;
			for (const animation of el.getAnimations()) {
				if (animation.id === 'chip-wash') animation.cancel();
			}
			el.animate([{ backgroundColor: 'var(--chip)' }, {}], {
				id: 'chip-wash',
				duration: MOTION_MS.slow,
				easing: 'cubic-bezier(.2,.8,.2,1)'
			});
		});
	}

	function focusChip(id: string) {
		void tick().then(() => {
			sectionEl?.querySelector<HTMLElement>(`[data-chip-id="${id}"] [data-action="edit"]`)?.focus();
		});
	}

	async function openComposerFromInvitation() {
		composerOpen = true;
		await tick();
		composerInput?.focus();
	}

	function handleRemove(id: string) {
		const index = agitations.findIndex((item) => item.id === id);
		const nextFocusId = agitations[index + 1]?.id ?? agitations[index - 1]?.id ?? null;
		onRemove(id);
		if (nextFocusId) {
			focusChip(nextFocusId);
		} else {
			composerOpen = false;
			void tick().then(() => invitationButton?.focus());
		}
	}

	function handleSubmit(event: SubmitEvent) {
		const before = new Set(agitations.map((item) => item.id));
		onSubmit(event);
		void tick().then(() => {
			const added = agitations.find((item) => !before.has(item.id));
			if (added) {
				composerOpen = true;
				washChip(added.id);
				composerInput?.focus();
			}
		});
	}

	/** A duplicate edit waiting for confirmation: the folded chip, its text, and the survivor. */
	let pendingMerge = $state<{ foldedId: string; foldingText: string; survivorId: string } | null>(
		null
	);
	const pendingSurvivorText = $derived(
		agitations.find((agitation) => agitation.id === pendingMerge?.survivorId)?.text ?? ''
	);
</script>

<!--
  Agitations section.
  Its own card beside Languages. The card is the panel step, the well inside it is
  the recess step and the chips take the panel step back, so the field reads as a
  well of named things rather than as a row of buttons on the page. Only the title
  pins while the card scrolls; the description scrolls away with the list, so the
  pinned band stays one line tall.
-->
<div bind:this={sectionEl} class="grid gap-2" data-testid="agitations-section">
	<ListFoldHeading
		title={m.domain_agitations()}
		{open}
		controls={bodyId}
		holders={holders.workersWithAny}
		onToggle={() => (open = !open)}
	/>
	{#if open}
		<div id={bodyId} class="grid gap-2" transition:fold={{ reduced: reducedMotion() }}>
			{#if showInvitation}
				<div class="pt-1">
					<Button
						bind:ref={invitationButton}
						type="button"
						variant="outline"
						class="min-h-tap md:min-h-(--control-h)"
						disabled={saving}
						onclick={openComposerFromInvitation}
					>
						{m.configuration_add_agitation()}
					</Button>
				</div>
			{:else}
				<Field.Description>{m.configuration_agitations_description()}</Field.Description>
				<form
					class="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-2 rounded-control bg-inset p-2"
					onsubmit={handleSubmit}
				>
					{#each agitations as agitation (agitation.id)}
						<span
							data-chip-id={agitation.id}
							class="inline-flex max-w-full min-w-0 items-center gap-1.5 rounded-item"
							transition:chip={{ reduced: reducedMotion() }}
							animate:chipFlip={{ reduced: reducedMotion() }}
						>
							<EditableChip
								text={agitation.text}
								editLabel={m.configuration_edit_value({ name: agitation.text })}
								removeLabel={m.configuration_remove_value({ name: agitation.text })}
								surface="pad"
								disabled={saving}
								onRemove={() => handleRemove(agitation.id)}
								onRename={(text) => onRename(agitation.id, text)}
								onRenamed={() => washChip(agitation.id)}
								onDuplicate={(text, survivorId) =>
									(pendingMerge = { foldedId: agitation.id, foldingText: text, survivorId })}
							/>
							<OutlineCount
								class="min-w-[1.5ch] text-xs"
								testId="list-worker-count"
								count={holders.byId.get(agitation.id) ?? 0}
							/>
						</span>
					{/each}
					<!-- The well is the boundary, so the field keeps its own focus ring and
			     gives up only its box: a caret you cannot find is a broken form. -->
					<Input
						bind:ref={composerInput}
						bind:value={newAgitationText}
						placeholder={agitations.length
							? m.configuration_add_another()
							: m.configuration_add_agitation()}
						class="min-h-tap min-w-0 flex-[1_1_9rem] border-0 bg-transparent px-2 shadow-none md:min-h-(--control-h)"
						aria-label={m.configuration_add_agitation()}
						aria-invalid={Boolean(error)}
						aria-describedby={error ? 'agitation-error' : undefined}
						disabled={saving}
						oninput={onInput}
						onkeydown={(event) => {
							if (event.key === 'Backspace' && !newAgitationText && agitations.length) {
								event.preventDefault();
								focusChip(agitations[agitations.length - 1].id);
							} else if (event.key === 'Escape') {
								event.preventDefault();
								event.stopPropagation();
								if (newAgitationText) {
									newAgitationText = '';
									onInput();
								} else if (agitations.length === 0) {
									composerOpen = false;
									void tick().then(() => invitationButton?.focus());
								}
							}
						}}
					/>
					<!-- Held while empty, so typing never wraps a new row into the well.
			     Default-size, so the section's one action speaks at the body step. -->
					<Button
						type="submit"
						variant="outline"
						class="min-h-tap md:min-h-(--control-h)"
						disabled={saving || !newAgitationText.trim()}
					>
						{m.common_add()}
					</Button>
				</form>
				{#if error}
					<p id="agitation-error" class="text-sm text-state-error" role="alert">
						{error}
					</p>
				{/if}
			{/if}
		</div>
	{/if}
</div>

<MergeConfirmDialog
	open={pendingMerge !== null}
	foldingText={pendingMerge?.foldingText ?? ''}
	survivorText={pendingSurvivorText}
	onConfirm={() => {
		const merge = pendingMerge;
		if (merge) {
			onMerge(merge.foldedId, merge.survivorId);
			focusChip(merge.survivorId);
		}
		pendingMerge = null;
	}}
	onCancel={() => (pendingMerge = null)}
/>
