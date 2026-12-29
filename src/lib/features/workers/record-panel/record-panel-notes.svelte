<script lang="ts">
	import {
		sectionHeading,
		headingWithCount,
		sectionTitle,
		sectionCount
	} from '#lib/features/workers/record-panel/section-styles.ts';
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
	import type { Worker, WorkerNoteEdit, WorkerNoteInput } from '#lib/domain-vocabulary.ts';
	import type { EditNumber } from '#lib/client/call.ts';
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
		refresh,
		onSaved
	}: {
		worker: Worker;
		headingId: string;
		/** Adds a Note. */
		onAddNote: (note: WorkerNoteInput) => Promise<EditNumber>;
		/** Takes one Note off by id. */
		onDeleteNote: (noteId: string) => Promise<EditNumber>;
		/** Rewrites one Note in place. */
		onEditNote: (edit: WorkerNoteEdit) => Promise<EditNumber>;
		refresh: () => Promise<void>;
		onSaved?: (report: DataTableEditReport) => void;
	} = $props();

	let heading = $state<HTMLHeadingElement | null>(null);
	const shown = $derived(sortedEntries(worker.notes));
</script>

<section aria-labelledby={headingId} class="grid gap-2">
	<div class={sectionHeading}>
		<div class={headingWithCount}>
			<h3 id={headingId} bind:this={heading} tabindex="-1" class={sectionTitle}>
				{m.workers_notes_heading()}
			</h3>
			<span class={sectionCount}>{worker.notes.length}</span>
		</div>
	</div>
	<RecordPanelNoteComposer {worker} onAdd={onAddNote} {refresh} {onSaved} />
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
