<script lang="ts">
	import type { EditNumber } from '#lib/client/call.ts';
	/**
	 * Relationships as chips: the other Worker's Assessment dot and name. The chip
	 * opens that Worker's record; its inline × takes the pair off both records at
	 * once, because a Relationship is one normalized pair. Removal reports through
	 * the status line, whose Undo puts the pair back.
	 */
	import { page } from '$app/state';
	import { tick } from 'svelte';
	import { recentRelationship } from '#lib/shared/workers/recent-relationship.svelte.ts';
	import PlusIcon from '@lucide/svelte/icons/plus';
	import XIcon from '@lucide/svelte/icons/x';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import * as Popover from '#lib/components/ui/popover/index.ts';
	import { relationshipCandidates } from './relationship-candidates.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { assessmentColorKey } from '#lib/shared/workers/assessment.ts';
	import { runSingleEdit } from '../data-table/bulk-actions/bulk-actions.ts';
	import type { DataTableEditReport } from '../data-table/features.ts';
	import type { Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { chip, chipFlip } from '#lib/shell/chip-motion.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';

	let {
		worker,
		workers,
		attributes,
		headingId,
		onSelectWorker,
		onShowOnMapping,
		onAddRelationship,
		onRemoveRelationship,
		refresh,
		onSaved
	}: {
		worker: Worker;
		workers: Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		headingId: string;
		onSelectWorker?: (workerId: string) => void;
		/** Opens this Worker on the Mapping. */
		onShowOnMapping?: (workerId: string) => void;
		/** Puts one pair back, which is what a removal's Undo sends. */
		onAddRelationship: (workerId: string, otherWorkerId: string) => Promise<EditNumber>;
		/** Takes one pair off both records. */
		onRemoveRelationship: (workerId: string, otherWorkerId: string) => Promise<EditNumber>;
		refresh: () => Promise<void>;
		onSaved?: (report: DataTableEditReport) => void;
	} = $props();

	let heading = $state<HTMLHeadingElement | null>(null);
	/** The pair whose removal is in flight, so its own chip cannot be pressed twice. */
	let removing = $state<string | null>(null);

	let adding = $state(false);
	let query = $state('');
	let saving = $state(false);
	let search = $state<HTMLInputElement | null>(null);
	let openButton = $state<HTMLButtonElement | null>(null);

	// The list belongs to one record: another Worker starts with it closed.
	$effect(() => {
		void worker.id;
		adding = false;
		query = '';
	});

	const candidates = $derived(
		adding ? relationshipCandidates(worker, workers, attributes, query) : null
	);

	async function openList() {
		adding = true;
		await tick();
		search?.focus();
	}

	async function closeList() {
		adding = false;
		query = '';
		await tick();
		openButton?.focus();
	}

	async function add(other: Worker) {
		if (saving) return;

		// Both ids and the names are read now, for the same reason as in `remove`.
		const workerId = worker.id;
		const otherWorkerId = other.id;
		const workerName = worker.name;
		const summary = m.workers_relationship_added({ worker: workerName, other: other.name });
		const addPair = onAddRelationship;

		saving = true;
		const report = await runSingleEdit({
			workerId,
			workerName,
			apply: async () => {
				const edit = await addPair(workerId, otherWorkerId);
				const wsId = page.data.worksite?.id;
				if (wsId) recentRelationship.publish(wsId, workerId, otherWorkerId);
				return edit;
			},
			onUndone: () => {
				const wsId = page.data.worksite?.id;
				if (wsId) recentRelationship.discardPair(wsId, workerId, otherWorkerId);
			},
			refresh,
			summary,
			fallback: m.workers_relationship_add_failed()
		});
		saving = false;
		onSaved?.(report);

		// A refused add keeps the list open so the organizer can try again.
		if (!report.error) await closeList();
	}

	const related = $derived(
		worker.relationships
			.map((id) => workers.find((candidate) => candidate.id === id))
			.filter((other): other is Worker => other !== undefined)
	);

	async function remove(other: Worker) {
		if (removing !== null) return;

		// Both ids are read now: the selection can move before the status line's
		// Undo runs, and that Undo must still name the pair it is putting back.
		const workerId = worker.id;
		const otherWorkerId = other.id;

		removing = otherWorkerId;
		const report = await runSingleEdit({
			workerId,
			workerName: worker.name,
			apply: async () => {
				const edit = await onRemoveRelationship(workerId, otherWorkerId);
				const wsId = page.data.worksite?.id;
				if (wsId) recentRelationship.discardPair(wsId, workerId, otherWorkerId);
				return edit;
			},
			onUndone: () => {
				const wsId = page.data.worksite?.id;
				if (wsId) recentRelationship.publish(wsId, workerId, otherWorkerId);
			},
			refresh,
			summary: m.workers_relationship_removed({ worker: worker.name, other: other.name }),
			fallback: m.workers_relationship_remove_failed()
		});
		removing = null;
		onSaved?.(report);

		// The × that was just pressed is gone with the chip, so focus moves up.
		if (!report.error) heading?.focus();
	}
</script>

<section aria-labelledby={headingId} class="grid grid-cols-[minmax(0,1fr)] gap-2">
	<div class="flex min-h-8 items-center justify-between gap-2">
		<div class="flex min-w-0 flex-wrap items-baseline gap-x-1.5">
			<h3 id={headingId} bind:this={heading} tabindex="-1" class="text-sm font-semibold text-ink">
				{m.workers_relationships_heading()}
			</h3>
			<span class="num text-[0.8125rem] font-normal text-ink-3" data-testid="relationship-count">
				{related.length}
			</span>
		</div>
		{#if !related.length}
			{@render addRelationshipTrigger()}
		{/if}
	</div>
	{#if related.length}
		<ul class="flex flex-wrap gap-2">
			{#each related as other (other.id)}
				<li
					transition:chip={{ reduced: reducedMotion() }}
					animate:chipFlip={{ reduced: reducedMotion() }}
					class="flex h-7 max-w-full items-center rounded-item bg-inset text-sm"
				>
					<!-- Kept raw: the left half of a split chip, joined to its remove control. -->
					<button
						type="button"
						class="flex h-full min-w-0 items-center gap-1.5 rounded-l-item pr-1 pl-2 hover:bg-hover focus-visible:outline-2 focus-visible:outline-focus"
						aria-label={m.workers_relationship_chip({
							name: other.name,
							assessment: assessmentLabel(other.assessment)
						})}
						onclick={() => onSelectWorker?.(other.id)}
					>
						<SwatchDot color={`var(--${assessmentColorKey(other.assessment)})`} />
						<span class="prose-value min-w-0 truncate" title={other.name}>{other.name}</span>
					</button>
					<!-- Kept raw: the right half of a split chip, joined to the worker button. -->
					<button
						type="button"
						class="flex h-full shrink-0 items-center rounded-r-item px-1.5 text-ink-3 hover:bg-hover hover:text-ink focus-visible:outline-2 focus-visible:outline-focus disabled:opacity-60"
						aria-label={m.workers_relationship_remove({ name: other.name })}
						disabled={removing !== null}
						onclick={() => void remove(other)}
					>
						<XIcon class="size-3.5" />
					</button>
				</li>
			{/each}
		</ul>
		{@render addRelationshipTrigger()}
	{/if}
	{#snippet addRelationshipTrigger()}
		<!-- The list is a popover over the panel, so opening it moves nothing around it. -->
		<Popover.Root
			open={adding}
			onOpenChange={(open) => {
				if (open) void openList();
				else void closeList();
			}}
		>
			<Popover.Trigger>
				{#snippet child({ props })}
					<Button
						{...props}
						type="button"
						variant="ghost"
						size="sm"
						tapTarget="wideCompact"
						class="shrink-0 justify-self-start"
						bind:ref={openButton}
					>
						<PlusIcon class="size-4" />
						{m.workers_relationship_add()}
					</Button>
				{/snippet}
			</Popover.Trigger>
			<Popover.Content
				align="start"
				collisionPadding={8}
				class="w-72 gap-2 p-2"
				onOpenAutoFocus={(event) => {
					event.preventDefault();
					search?.focus();
				}}
				onCloseAutoFocus={(event) => event.preventDefault()}
			>
				{#if candidates}
					<div class="grid grid-cols-[minmax(0,1fr)] gap-2">
						<Input
							bind:ref={search}
							bind:value={query}
							type="search"
							placeholder={m.workers_relationship_search()}
							aria-label={m.workers_relationship_search_aria()}
							disabled={saving}
							onkeydown={(event) => {
								if (event.key === 'Escape') {
									event.preventDefault();
									event.stopPropagation();
									void closeList();
								}
							}}
						/>
						{#if candidates.matches.length}
							<ul
								aria-label={m.workers_relationship_list_aria()}
								class="grid max-h-56 grid-cols-[minmax(0,1fr)] gap-0.5 overflow-y-auto overscroll-contain pb-1"
							>
								{#each candidates.matches as { worker: candidate, detail } (candidate.id)}
									<li>
										<!-- Kept raw: a full-width candidate row with a swatch, not a button variant. -->
										<button
											type="button"
											class="flex min-h-tap w-full items-center gap-2 rounded-item px-2 py-1 text-left text-sm hover:bg-hover focus-visible:outline-2 focus-visible:outline-focus disabled:opacity-60 lg:min-h-8"
											aria-label={detail
												? `${m.workers_relationship_chip({ name: candidate.name, assessment: assessmentLabel(candidate.assessment) })}, ${detail}`
												: m.workers_relationship_chip({
														name: candidate.name,
														assessment: assessmentLabel(candidate.assessment)
													})}
											disabled={saving}
											onclick={() => void add(candidate)}
										>
											<SwatchDot color={`var(--${assessmentColorKey(candidate.assessment)})`} />
											<span class="prose-value min-w-0 flex-1 truncate" title={candidate.name}
												>{candidate.name}</span
											>
											{#if detail}
												<span class="shrink-0 text-xs text-ink-3">{detail}</span>
											{/if}
										</button>
									</li>
								{/each}
							</ul>
						{:else}
							<p class="px-2 text-sm text-ink-3">
								{query.trim() ? m.workers_relationship_no_match() : m.workers_relationship_none()}
							</p>
						{/if}
						<!-- The footer sits below the scrolling list, never over it. -->
						<div class="flex items-center justify-between gap-2 border-t border-rule pt-2">
							{#if candidates.more}
								<p class="min-w-0 px-2 text-xs text-ink-3">{m.workers_relationship_narrow()}</p>
							{/if}
							<Button
								type="button"
								variant="ghost"
								size="sm"
								tapTarget="wideCompact"
								class="ml-auto"
								onclick={() => void closeList()}
							>
								{m.common_done()}
							</Button>
						</div>
					</div>
				{/if}
			</Popover.Content>
		</Popover.Root>
	{/snippet}
	{#if related.length && onShowOnMapping}
		<Button
			type="button"
			variant="ghost"
			size="sm"
			tapTarget="wideCompact"
			class="justify-self-start"
			onclick={() => onShowOnMapping(worker.id)}
		>
			{m.workers_relationships_mapping()}
		</Button>
	{/if}
</section>
