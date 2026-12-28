<script lang="ts">
	import { DropdownMenu as DropdownMenuPrimitive } from 'bits-ui';
	import { cn } from '#lib/utils.ts';

	let {
		ref = $bindable(null),
		class: className,
		inset,
		variant = 'default',
		...restProps
	}: DropdownMenuPrimitive.ItemProps & {
		inset?: boolean;
		variant?: 'default' | 'destructive';
	} = $props();
</script>

<DropdownMenuPrimitive.Item
	bind:ref
	data-slot="dropdown-menu-item"
	data-inset={inset}
	data-variant={variant}
	class={cn(
		"group/dropdown-menu-item relative flex min-h-tap cursor-default items-center gap-2.5 rounded-none px-3 py-2 text-sm font-normal outline-hidden select-none focus:bg-hover focus:text-ink not-data-[variant=destructive]:focus:**:text-ink data-inset:pl-9.5 data-[variant=destructive]:text-state-error data-[variant=destructive]:focus:bg-state-error/10 data-[variant=destructive]:focus:text-state-error lg:min-h-0 dark:data-[variant=destructive]:focus:bg-state-error/20 data-disabled:pointer-events-none data-disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0 [&_svg:not([class*='size-'])]:size-4 data-[variant=destructive]:*:[svg]:text-state-error",
		className
	)}
	{...restProps}
/>
