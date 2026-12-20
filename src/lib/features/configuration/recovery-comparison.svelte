<script lang="ts">
	import type { SyncConflictBranch } from '#lib/client/generated/SyncConflictBranch.ts';
	import type { SyncStatus } from '#lib/client/generated/SyncStatus.ts';
	import { buildRecoveryComparison } from './recovery-comparison.ts';

	let {
		worksiteName,
		status,
		proposedAction,
		branch
	}: {
		worksiteName: string | undefined;
		status: SyncStatus | undefined;
		proposedAction?: string;
		branch?: SyncConflictBranch;
	} = $props();

	const model = $derived(buildRecoveryComparison({ worksiteName, status, proposedAction, branch }));
	const columns = $derived([model.local, model.proposed, model.waiting]);
</script>

<div class="grid grid-cols-1 gap-4 min-[42rem]:grid-cols-3" data-recovery-comparison>
	{#each columns as column (column.heading)}
		<section
			class="grid min-w-0 content-start gap-1 rounded-control border border-rule bg-inset p-3"
		>
			<h3 class="key">{column.heading}</h3>
			<p class="text-sm font-medium break-words text-ink tabular-nums">{column.body}</p>
			{#if column.detail}
				<p class="text-xs break-words text-ink-3">{column.detail}</p>
			{/if}
		</section>
	{/each}
</div>
