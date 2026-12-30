<script lang="ts">
	import SectionCard from '#lib/shared/ui/section-card.svelte';
	import { m } from '#lib/paraglide/messages.js';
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
		savedGoal: number;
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
		savedGoal
	}: Props = $props();
</script>

<SectionCard
	data-testid="worksite-card"
	spacing="compact"
	class="inset-shadow-[0_2px_0_var(--ink)]"
>
	<div class="grid min-w-0 gap-3 md:grid-cols-[minmax(0,1fr)_auto] md:items-center md:gap-6">
		<div class="grid min-w-0 gap-1">
			<WorksiteNameEditor bind:name {savedName} bind:editing {saving} {dirty} />
			<span class="text-sm text-ink-3 tabular-nums"
				>{m.configuration_count_workers({ count: workerCount })}</span
			>
		</div>
		<CommitteeGoalEditor bind:committeeGoal {savedGoal} error={committeeGoalError} {saving} />
	</div>
</SectionCard>
