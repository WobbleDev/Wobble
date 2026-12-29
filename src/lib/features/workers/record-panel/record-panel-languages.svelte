<script lang="ts">
	import {
		chipGrid,
		sectionHeading,
		headingWithCount,
		sectionTitle,
		sectionCount,
		recordChip,
		chipText,
		removeChip,
		addChip
	} from '#lib/features/workers/record-panel/section-styles.ts';
	import type { EditNumber } from '#lib/client/call.ts';
	/**
	 * Languages as chips, in the same style as Agitations: only the ones this Worker
	 * speaks, each with a × that removes it, and an Add language menu that offers the
	 * Worksite's other Languages. Either way the whole list is written at once and
	 * reported through the status line, whose Undo puts the previous list back.
	 */
	import PlusIcon from '@lucide/svelte/icons/plus';
	import XIcon from '@lucide/svelte/icons/x';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import { runSingleEdit } from '../data-table/bulk-actions/bulk-actions.ts';
	import type { DataTableEditReport } from '../data-table/features.ts';
	import type { Language, Worker } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { chip, chipFlip } from '#lib/shell/chip-motion.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';

	let {
		worker,
		languages,
		headingId,
		onUpdate,
		refresh,
		onSaved
	}: {
		worker: Worker;
		languages: readonly Language[];
		headingId: string;
		/** Bound to this Worker by the panel: writes the whole Language list. */
		onUpdate: (languageIds: string[]) => Promise<EditNumber>;
		refresh: () => Promise<void>;
		onSaved?: (report: DataTableEditReport) => void;
	} = $props();

	let saving = $state(false);
	let heading = $state<HTMLHeadingElement | null>(null);

	/** The Worksite's Languages this Worker speaks, in the Worksite's order. */
	const spoken = $derived(languages.filter((language) => worker.languages.includes(language.id)));
	/** The ones still to add. */
	const available = $derived(
		languages.filter((language) => !worker.languages.includes(language.id))
	);

	/** Writes the list with one Language added or taken out. */
	async function change(language: Language, add: boolean) {
		if (saving) return;
		const held = worker.languages;
		const next = add ? [...held, language.id] : held.filter((id) => id !== language.id);
		const write = onUpdate;

		saving = true;
		const report = await runSingleEdit({
			workerId: worker.id,
			workerName: worker.name,
			apply: () => write(next),
			refresh,
			summary: m.workers_languages_saved({ name: worker.name }),
			fallback: m.workers_languages_failed()
		});
		saving = false;
		onSaved?.(report);

		// The × that was just pressed is gone with the chip, so focus moves up.
		if (!add && !report.error) heading?.focus();
	}
</script>

<section aria-labelledby={headingId} class={chipGrid}>
	<div class={sectionHeading}>
		<div class={headingWithCount}>
			<h3 id={headingId} bind:this={heading} tabindex="-1" class={sectionTitle}>
				{m.workers_languages_heading()}
			</h3>
			<span class={sectionCount}>{spoken.length}</span>
		</div>
		{#if !spoken.length && languages.length > 0 && available.length > 0}
			{@render addLanguageTrigger()}
		{/if}
	</div>
	{#if spoken.length}
		<ul class="flex flex-wrap gap-2">
			{#each spoken as language (language.id)}
				<li
					transition:chip={{ reduced: reducedMotion() }}
					animate:chipFlip={{ reduced: reducedMotion() }}
					class={recordChip}
				>
					<span class={chipText} title={language.name}>{language.name}</span>
					<!-- Kept raw: the remove control is joined to the chip's right edge; the ui Button's radius and border break that join. -->
					<button
						type="button"
						class={removeChip}
						aria-label={m.workers_language_remove({ name: language.name })}
						disabled={saving}
						onclick={() => void change(language, false)}
					>
						<XIcon class="size-3.5" />
					</button>
				</li>
			{/each}
		</ul>
		{#if available.length}
			{@render addLanguageTrigger()}
		{/if}
	{/if}
	{#if languages.length === 0}
		<p class="text-sm text-ink-3">{m.workers_languages_none()}</p>
	{/if}
	{#snippet addLanguageTrigger()}
		<!-- A menu over the panel, so opening it moves nothing. -->
		<DropdownMenu.Root>
			<DropdownMenu.Trigger>
				{#snippet child({ props })}
					<Button
						{...props}
						type="button"
						variant="ghost"
						size="sm"
						tapTarget="wideCompact"
						class={addChip}
						disabled={saving}
					>
						<PlusIcon class="size-4" />
						{m.workers_language_add()}
					</Button>
				{/snippet}
			</DropdownMenu.Trigger>
			<DropdownMenu.Content align="start" class="max-h-64 overflow-y-auto">
				{#each available as language (language.id)}
					<DropdownMenu.Item onSelect={() => void change(language, true)}>
						{language.name}
					</DropdownMenu.Item>
				{/each}
			</DropdownMenu.Content>
		</DropdownMenu.Root>
	{/snippet}
</section>
