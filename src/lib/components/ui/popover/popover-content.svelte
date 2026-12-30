<script lang="ts">
	import { Popover as PopoverPrimitive } from 'bits-ui';
	import { onCloseFocusLanding } from '#lib/shared/focus-landing.ts';
	import { cn, type WithoutChildrenOrChild } from '#lib/utils.ts';
	import PopoverPortal from './popover-portal.svelte';
	import type { ComponentProps } from 'svelte';

	let {
		ref = $bindable(null),
		class: className,
		sideOffset = 4,
		align = 'center',
		portalProps,
		onCloseAutoFocus,
		...restProps
	}: PopoverPrimitive.ContentProps & {
		portalProps?: WithoutChildrenOrChild<ComponentProps<typeof PopoverPortal>>;
	} = $props();
</script>

<PopoverPortal {...portalProps}>
	<PopoverPrimitive.Content
		bind:ref
		data-slot="popover-content"
		data-overlay-kind="popover"
		{sideOffset}
		{align}
		onCloseAutoFocus={onCloseFocusLanding(onCloseAutoFocus)}
		class={cn(
			'z-50 flex w-72 max-w-[calc(100vw-1rem)] origin-(--bits-popover-content-transform-origin) flex-col gap-4 rounded-surface border border-rule bg-panel p-4 text-sm text-ink shadow-lg outline-hidden duration-(--motion-disclosure) ease-out data-[side=bottom]:slide-in-from-top-1 data-[side=left]:slide-in-from-right-1 data-[side=right]:slide-in-from-left-1 data-[side=top]:slide-in-from-bottom-1 data-open:animate-in data-open:fade-in-0 data-open:zoom-in-98 data-closed:animate-out data-closed:fade-out-0 data-closed:zoom-out-98',
			className
		)}
		{...restProps}
	/>
</PopoverPortal>
