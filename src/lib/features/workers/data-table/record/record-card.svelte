<script lang="ts" module>
	import type { ComponentProps } from 'svelte';
	import RecordPanel from '../../record-panel/record-panel.svelte';

	type PanelProps = ComponentProps<typeof RecordPanel>;
	/** What the table only passes through to the record. */
	export type RecordActions = Required<
		Pick<
			PanelProps,
			| 'onUpdateAttribute'
			| 'onUpdateLanguages'
			| 'onAddNote'
			| 'onDeleteNote'
			| 'onEditNote'
			| 'onAddRelationship'
			| 'onRemoveRelationship'
			| 'onAssignAgitation'
			| 'onUnassignAgitation'
			| 'onCreateAgitation'
			| 'onDeleteWorker'
			| 'onRefresh'
		>
	>;
</script>

<script lang="ts">
	/** The Worker record card: a side panel on desktop, a sheet below `lg`. */
	import { fly, type FlyParams } from 'svelte/transition';

	type Shared =
		| 'workers'
		| 'attributes'
		| 'agitations'
		| 'languages'
		| 'cohort'
		| 'onShowOnMapping'
		| 'onSelectWorker'
		| 'onEditSaved'
		| 'onBeforeDelete'
		| 'onAfterDelete';
	type Creating = NonNullable<PanelProps['creating']> | null;
	type Props = Required<Pick<PanelProps, Shared | 'origin'>> & {
		actions: RecordActions;
		isMobile: boolean;
		/** Desktop: whether the card is up, how it moves, and what it shows. */
		open: boolean;
		motion: FlyParams;
		railWorker: PanelProps['worker'];
		railCreating: Creating;
		onCloseRail: () => void;
		sheetWorker: PanelProps['worker'];
		sheetCreating: Creating;
		sheetCheckedCount: number;
		summaryOpen: boolean;
		onCloseSheet: () => void;
	};

	let {
		actions,
		isMobile,
		open,
		motion,
		railWorker,
		railCreating,
		onCloseRail,
		sheetWorker,
		sheetCreating,
		sheetCheckedCount,
		summaryOpen,
		onCloseSheet,
		workers,
		attributes,
		agitations,
		languages,
		origin,
		cohort,
		onShowOnMapping,
		onSelectWorker,
		onEditSaved,
		onBeforeDelete,
		onAfterDelete
	}: Props = $props();
</script>

{#snippet record(sheet: boolean)}
	<RecordPanel
		{...actions}
		presentation={sheet ? 'sheet' : 'rail'}
		worker={sheet ? sheetWorker : railWorker}
		creating={sheet ? sheetCreating : railCreating}
		checkedCount={sheet ? sheetCheckedCount : 0}
		summaryOpen={sheet && summaryOpen}
		origin={sheet ? null : origin}
		onClose={sheet ? onCloseSheet : onCloseRail}
		{workers}
		{attributes}
		{agitations}
		{languages}
		{cohort}
		{onShowOnMapping}
		{onSelectWorker}
		{onEditSaved}
		{onBeforeDelete}
		{onAfterDelete}
	/>
{/snippet}

{#if !isMobile && open}
	<div
		class="absolute -top-2.5 right-0 -bottom-2.5 z-30 flex min-h-0"
		data-testid="record-card"
		transition:fly={motion}
	>
		{@render record(false)}
	</div>
{/if}
{#if isMobile}
	{@render record(true)}
{/if}
