<script lang="ts">
	import PreferencePreview from './preference-preview.svelte';
	import Check from '@lucide/svelte/icons/check';
	import * as Field from '#lib/components/ui/field/index.ts';
	import * as ToggleGroup from '#lib/components/ui/toggle-group/index.ts';

	let {
		id,
		name,
		options,
		selected,
		apply
	}: {
		/** Stable, untranslated prefix for the option keys' IDs; display copy never names an ID. */
		id: 'theme' | 'density';
		name: string;
		options: ReadonlyArray<{ value: string; label: string; key: string }>;
		selected: string;
		apply: (value: string) => void;
	} = $props();
</script>

<Field.FieldSet class="px-6 pb-6">
	<Field.FieldLegend class="sr-only">{name}</Field.FieldLegend>
	<ToggleGroup.Root
		type="single"
		spacing={3}
		aria-label={name}
		value={selected}
		onValueChange={apply}
		class="grid w-full grid-cols-1 items-stretch @md:grid-cols-3"
	>
		{#each options as option (option.value)}
			{@const keyId = `${id}-${option.value}-key`}
			<ToggleGroup.Item
				value={option.value}
				aria-describedby={keyId}
				class="group/cell relative flex h-auto min-h-tap min-w-0 flex-col items-start justify-start gap-1 rounded-control border border-rule-strong bg-panel px-4 py-3 text-left whitespace-normal transition-colors duration-(--motion-fast) hover:bg-hover focus-visible:ring-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus focus-visible:outline-solid data-[state=on]:border-action data-[state=on]:bg-inset data-[state=on]:text-ink data-[state=on]:hover:bg-inset md:min-h-0 @max-md:grid @max-md:grid-cols-[auto_minmax(0,1fr)] @max-md:items-center @max-md:gap-x-3"
			>
				<PreferencePreview kind={id} value={option.value} />

				<span class="flex w-full min-w-0 items-center justify-between gap-1 text-sm font-medium">
					<span class="min-w-0 break-words">{option.label}</span><Check
						aria-hidden="true"
						class="size-4 shrink-0 opacity-0 transition-opacity duration-(--motion-fast) group-data-[state=on]/cell:opacity-100"
					/>
				</span>
				<span id={keyId} class="min-w-0 text-xs leading-snug break-words text-ink-3">
					{option.key}
				</span>
			</ToggleGroup.Item>
		{/each}
	</ToggleGroup.Root>
</Field.FieldSet>
