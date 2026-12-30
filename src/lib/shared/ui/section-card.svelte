<script lang="ts" module>
	import { panelSurface } from './panel-styles.ts';
	import { tv } from 'tailwind-variants';

	// Settings uses the same surface on its own section so scoped state styles still apply.
	export const sectionSurface = tv({
		base: ['grid', panelSurface],
		variants: {
			spacing: {
				normal: 'gap-4 p-6',
				compact: 'gap-3 px-6 py-4',
				rows: ''
			}
		},
		defaultVariants: { spacing: 'normal' }
	});
</script>

<script lang="ts">
	import { cn } from '#lib/utils.ts';
	import type { Snippet } from 'svelte';
	import type { HTMLAttributes } from 'svelte/elements';
	import type { VariantProps } from 'tailwind-variants';

	let {
		class: className,
		spacing,
		children,
		...restProps
	}: HTMLAttributes<HTMLElement> &
		VariantProps<typeof sectionSurface> & { children: Snippet } = $props();
</script>

<section class={cn(sectionSurface({ spacing }), className)} {...restProps}>
	{@render children()}
</section>
