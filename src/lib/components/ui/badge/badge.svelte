<script lang="ts" module>
	import { type VariantProps, tv } from 'tailwind-variants';

	export const badgeVariants = tv({
		base: 'h-5 gap-1 rounded-full border border-transparent px-2 py-0.5 text-xs font-medium transition-all has-data-[icon=inline-end]:pr-1.5 has-data-[icon=inline-start]:pl-1.5 [&>svg]:size-3! group/badge inline-flex w-fit shrink-0 items-center justify-center overflow-hidden whitespace-nowrap focus-visible:border-focus focus-visible:ring-[3px] focus-visible:ring-focus aria-invalid:border-state-error aria-invalid:ring-state-error/20 dark:aria-invalid:ring-state-error/40 [&>svg]:pointer-events-none',
		variants: {
			variant: {
				default: 'bg-action text-on-action [a]:hover:bg-action-hover',
				secondary: 'bg-inset text-ink [a]:hover:bg-inset/80',
				destructive:
					'bg-state-error/10 [a]:hover:bg-state-error/20 focus-visible:ring-state-error/20 dark:focus-visible:ring-state-error/40 text-state-error',
				outline: 'border-rule-strong text-ink [a]:hover:bg-inset [a]:hover:text-ink-3',
				ghost: 'hover:bg-inset hover:text-ink-3 dark:hover:bg-inset/50',
				link: 'text-action underline-offset-4 hover:underline'
			}
		},
		defaultVariants: {
			variant: 'default'
		}
	});

	export type BadgeVariant = VariantProps<typeof badgeVariants>['variant'];
</script>

<script lang="ts">
	import { cn, type WithElementRef } from '#lib/utils.ts';
	import type { HTMLAnchorAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		href,
		class: className,
		variant = 'default',
		children,
		...restProps
	}: WithElementRef<HTMLAnchorAttributes> & {
		variant?: BadgeVariant;
	} = $props();
</script>

<svelte:element
	this={href ? 'a' : 'span'}
	bind:this={ref}
	data-slot="badge"
	{href}
	class={cn(badgeVariants({ variant }), className)}
	{...restProps}
>
	{@render children?.()}
</svelte:element>
