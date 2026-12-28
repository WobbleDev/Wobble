<script lang="ts">
	import { cn, type WithElementRef, type WithoutChildren } from '#lib/utils.ts';
	import type { HTMLTextareaAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		value = $bindable(),
		class: className,
		'data-slot': dataSlot = 'textarea',
		...restProps
	}: WithoutChildren<WithElementRef<HTMLTextareaAttributes>> = $props();
</script>

<textarea
	bind:this={ref}
	data-slot={dataSlot}
	class={cn(
		'flex field-sizing-content min-h-16 w-full resize-none rounded-control border border-rule-strong bg-panel px-2.5 py-1 text-sm transition-[color,box-shadow,background-color] outline-none placeholder:text-ink-3 focus-visible:border-focus focus-visible:ring-0 focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus focus-visible:outline-solid disabled:cursor-not-allowed disabled:opacity-50 aria-invalid:border-state-error aria-invalid:ring-2 aria-invalid:ring-state-error/20 dark:aria-invalid:ring-state-error/40',
		className
	)}
	bind:value
	{...restProps}></textarea>
