<script lang="ts">
	import { cn, type WithElementRef } from '#lib/utils.ts';
	import type { HTMLAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> = $props();
</script>

<div
	bind:this={ref}
	data-slot="sheet-footer"
	class={cn(
		'mt-auto flex flex-col gap-2 p-(--overlay-inset) sm:flex-row sm:flex-wrap sm:items-center sm:justify-end max-sm:[&>*]:w-full',
		className
	)}
	{...restProps}
>
	{@render children?.()}
</div>
