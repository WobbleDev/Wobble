<script lang="ts">
	import PreferencePreview from './preference-preview.svelte';
	import Check from '@lucide/svelte/icons/check';
	import * as Field from '#lib/components/ui/field/index.ts';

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

	let groupEl = $state<HTMLElement | null>(null);

	function handleKeydown(event: KeyboardEvent, index: number) {
		const count = options.length;
		if (count === 0) return;
		let nextIndex = -1;
		if (event.key === 'ArrowRight' || event.key === 'ArrowDown') {
			nextIndex = (index + 1) % count;
		} else if (event.key === 'ArrowLeft' || event.key === 'ArrowUp') {
			nextIndex = (index - 1 + count) % count;
		} else if (event.key === 'Home') {
			nextIndex = 0;
		} else if (event.key === 'End') {
			nextIndex = count - 1;
		}
		if (nextIndex < 0) return;
		event.preventDefault();
		const nextOption = options[nextIndex];
		if (nextOption && nextOption.value !== selected) {
			apply(nextOption.value);
		}
		const radios = groupEl?.querySelectorAll<HTMLButtonElement>('[role="radio"]');
		radios?.[nextIndex]?.focus();
	}
</script>

<Field.FieldSet class="px-6 pb-6">
	<Field.FieldLegend class="sr-only">{name}</Field.FieldLegend>
	<div
		bind:this={groupEl}
		role="radiogroup"
		aria-label={name}
		class="grid w-full grid-cols-1 items-stretch gap-3 @md:grid-cols-3"
	>
		{#each options as option, index (option.value)}
			{@const keyId = `${id}-${option.value}-key`}
			{@const isSelected = option.value === selected}
			<button
				type="button"
				role="radio"
				aria-checked={isSelected}
				aria-describedby={keyId}
				data-state={isSelected ? 'on' : 'off'}
				tabindex={isSelected ? 0 : -1}
				onclick={() => {
					if (!isSelected) apply(option.value);
				}}
				onkeydown={(event) => handleKeydown(event, index)}
				class="group/cell relative flex h-auto min-h-tap min-w-0 cursor-pointer flex-col items-start justify-start gap-1 rounded-control border border-rule-strong bg-panel px-4 py-3 text-left whitespace-normal transition-colors duration-(--motion-fast) hover:bg-hover focus-visible:ring-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus focus-visible:outline-solid data-[state=on]:border-action data-[state=on]:bg-inset data-[state=on]:text-ink data-[state=on]:hover:bg-inset md:min-h-0 @max-md:grid @max-md:grid-cols-[auto_minmax(0,1fr)] @max-md:items-center @max-md:gap-x-3 coarse:min-h-tap"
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
			</button>
		{/each}
	</div>
</Field.FieldSet>
