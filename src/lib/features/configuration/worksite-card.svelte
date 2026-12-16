<script lang="ts">
	import { getContext } from 'svelte';
	import SectionCard from '#lib/shared/ui/section-card.svelte';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { scrollToSection } from '#lib/shared/sync/scroll-to-section.ts';
	import { navSyncLabel, syncDotClass, syncDotTone } from '#lib/shared/sync/status-summary.ts';
	import CommitteeGoalEditor from './committee-goal-editor.svelte';
	import WorksiteNameEditor from './worksite-name-editor.svelte';

	type Props = {
		name?: string;
		savedName: string;
		editing?: boolean;
		saving: boolean;
		dirty: boolean;
		committeeGoal?: string;
		committeeGoalError: string;
		workerCount: number;
		reducedMotion?: boolean;
	};

	let {
		name = $bindable(''),
		savedName,
		editing = $bindable(false),
		saving,
		dirty,
		committeeGoal = $bindable(''),
		committeeGoalError,
		workerCount,
		reducedMotion = false
	}: Props = $props();

	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const toneClass = $derived(syncDotClass(syncDotTone(sync.status)));
	const label = $derived(navSyncLabel(sync.status));
</script>

<!--
  The Worksite card: the name at the top and the Committee coverage goal directly
  beneath it, because both describe this Worksite rather than anything inside it.
  It carries no deletion control; that lives in the danger zone at the foot.
-->
<SectionCard data-testid="worksite-card">
	<div class="grid gap-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-center md:gap-6">
		<div class="grid min-w-0 gap-2">
			<WorksiteNameEditor bind:name {savedName} bind:editing {saving} {dirty} />
			<div
				class="flex flex-wrap items-center gap-x-3 gap-y-1 text-sm text-ink-3"
				data-worksite-bar-sync
			>
				<span>{m.configuration_count_workers({ count: workerCount })}</span>
				<span aria-hidden="true">·</span>
				<span class="inline-flex items-center gap-1.5">
					<span class="size-2 shrink-0 rounded-full {toneClass}" aria-hidden="true"></span>
					<span>{m.configuration_sync_status({ status: label })}</span>
				</span>
				<button
					type="button"
					class="rounded-control px-1.5 py-0.5 text-sm font-medium text-ink-2 underline-offset-2 hover:bg-hover hover:underline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-ring focus-visible:outline-solid"
					onclick={() => scrollToSection('sync', { reducedMotion, highlight: true })}
				>
					{m.configuration_sync_jump()}
				</button>
			</div>
		</div>
		<CommitteeGoalEditor bind:committeeGoal error={committeeGoalError} {saving} />
	</div>
</SectionCard>
