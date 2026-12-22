<script lang="ts">
	/**
	 * Notes: the composer that adds one, then the list, newest conversation day
	 * first, whitespace preserved.
	 *
	 * Deleting a Note takes its own control with it, so focus lands on the
	 * section's heading rather than on nothing. Undo lives in the status line
	 * and brings the Note back exactly where it was.
	 */
	import { sortedEntries } from './notes-order.ts';
	import RecordPanelNoteEntry from './record-panel-note-entry.svelte';
	import RecordPanelNoteComposer from './record-panel-note-composer.svelte';
	import type { DataTableEditReport } from '../data-table/features.ts';
	import type {
		Worker,
		WorkerNote,
		WorkerNoteEdit,
		WorkerNoteInput
	} from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { fade, fly } from 'svelte/transition';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS, transitionParams } from '#lib/shell/motion-tokens.ts';

	let {
		worker,
		headingId,
		onAddNote,
		onDeleteNote,
		onEditNote,
		onRestoreNote,
		refresh,
		onSaved
	}: {
		worker: Worker;
		headingId: string;
		/** Adds a Note and answers the stored record. */
		onAddNote: (note: WorkerNoteInput) => Promise<Worker>;
		/** Takes one Note off by id. */
		onDeleteNote: (noteId: string) => Promise<void>;
		/** Rewrites one Note in place. */
		onEditNote: (edit: WorkerNoteEdit) => Promise<void>;
		/** Puts a deleted Note back exactly as it was. */
		onRestoreNote: (note: WorkerNote) => Promise<void>;
		refresh: () => Promise<void>;
		onSaved?: (report: DataTableEditReport) => void;
	} = $props();

	let heading = $state<HTMLHeadingElement | null>(null);
	const shown = $derived(sortedEntries(worker.notes));
</script>

<section aria-labelledby={headingId} class="grid gap-2">
	<div class="flex min-h-8 items-center justify-between gap-2">
		<div class="flex min-w-0 flex-wrap items-baseline gap-x-1.5">
			<h3 id={headingId} bind:this={heading} tabindex="-1" class="text-sm font-semibold text-ink">
				{m.workers_notes_heading()}
			</h3>
			<span class="num text-[0.8125rem] font-normal text-ink-3">{worker.notes.length}</span>
		</div>
	</div>
	<RecordPanelNoteComposer {worker} onAdd={onAddNote} onDelete={onDeleteNote} {refresh} {onSaved} />
	{#if worker.notes.length}
		<ul class="grid gap-4">
			{#each shown as note (note.id)}
				<li
					in:fly={{ y: -4, opacity: 0.45, ...transitionParams(MOTION_MS.base, reducedMotion()) }}
					out:fade={transitionParams(MOTION_MS.fast, reducedMotion())}
				>
					<RecordPanelNoteEntry
						{worker}
						{note}
						onEdit={onEditNote}
						onDelete={onDeleteNote}
						onRestore={onRestoreNote}
						onDeleted={() => heading?.focus()}
						{refresh}
						{onSaved}
					/>
				</li>
			{/each}
		</ul>
	{:else}
		<p class="text-sm text-ink-3">{m.workers_notes_empty()}</p>
	{/if}
</section>
