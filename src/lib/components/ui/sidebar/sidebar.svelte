<script lang="ts">
	import * as Sheet from '#lib/components/ui/sheet/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { cn, type WithElementRef } from '#lib/utils.ts';
	import { SIDEBAR_WIDTH_MOBILE } from './constants.ts';
	import { useSidebar } from './context.svelte.ts';
	import type { HTMLAttributes } from 'svelte/elements';

	let {
		ref = $bindable(null),
		railReveal = false,
		mobileTitle,
		mobileDescription,
		side = 'left',
		variant = 'sidebar',
		collapsible = 'offcanvas',
		class: className,
		children,
		...restProps
	}: WithElementRef<HTMLAttributes<HTMLDivElement>> & {
		railReveal?: boolean;
		mobileTitle?: string;
		mobileDescription?: string;
		side?: 'left' | 'right';
		variant?: 'sidebar' | 'floating' | 'inset';
		collapsible?: 'offcanvas' | 'icon' | 'none';
	} = $props();

	const sidebar = useSidebar();
	const resolvedMobileTitle = $derived(mobileTitle ?? m.nav_worksite());
	const resolvedMobileDescription = $derived(mobileDescription ?? m.nav_mobile_description());
</script>

{#if collapsible === 'none'}
	<div
		class={cn('flex h-full w-(--sidebar-width) flex-col bg-nav text-ink', className)}
		bind:this={ref}
		{...restProps}
	>
		{@render children?.()}
	</div>
{:else if sidebar.isMobile}
	<Sheet.Root bind:open={() => sidebar.openMobile, (v) => sidebar.setOpenMobile(v)} {...restProps}>
		<Sheet.Content
			bind:ref
			data-sidebar="sidebar"
			data-slot="sidebar"
			data-mobile="true"
			class={cn(
				// The rail sheet keeps its close control: the scrim is the only other
				// way out, and at 18rem a tap target it is not.
				'w-[min(var(--sidebar-width),calc(100vw-2rem))] bg-nav p-0 text-ink',
				className
			)}
			style="--sidebar-width: {SIDEBAR_WIDTH_MOBILE};"
			{side}
		>
			<Sheet.Header class="sr-only">
				<Sheet.Title>{resolvedMobileTitle}</Sheet.Title>
				<Sheet.Description>{resolvedMobileDescription}</Sheet.Description>
			</Sheet.Header>
			<nav aria-label={resolvedMobileTitle} class="flex h-full w-full flex-col">
				{@render children?.()}
			</nav>
		</Sheet.Content>
	</Sheet.Root>
{:else}
	<div
		bind:this={ref}
		class="group peer hidden text-ink lg:block"
		data-state={sidebar.state}
		data-collapsible={sidebar.state === 'collapsed' ? collapsible : ''}
		data-variant={variant}
		data-side={side}
		data-slot="sidebar"
		data-rail-enter={railReveal ? 'rail' : undefined}
	>
		<!-- This is what handles the sidebar gap on desktop -->
		<div
			data-slot="sidebar-gap"
			class={cn(
				'relative w-(--sidebar-width) bg-transparent transition-[width] duration-(--motion-base) ease-(--ease-out)',
				'group-data-[collapsible=offcanvas]:w-0',
				'group-data-[side=right]:rotate-180',
				variant === 'floating' || variant === 'inset'
					? 'group-data-[collapsible=icon]:w-[calc(var(--sidebar-width-icon)_+_(--spacing(4)))]'
					: 'group-data-[collapsible=icon]:w-(--sidebar-width-icon)'
			)}
		></div>
		<div
			data-slot="sidebar-container"
			data-side={side}
			class={cn(
				'fixed inset-y-0 z-10 hidden h-svh w-(--sidebar-width) transition-[left,right,width] duration-(--motion-base) ease-(--ease-out) data-[side=left]:start-0 data-[side=left]:group-data-[collapsible=offcanvas]:start-[calc(var(--sidebar-width)_*_-1)] data-[side=right]:end-0 data-[side=right]:group-data-[collapsible=offcanvas]:end-[calc(var(--sidebar-width)_*_-1)] lg:flex',
				// Adjust the padding for floating and inset variants.
				variant === 'floating' || variant === 'inset'
					? 'p-2 group-data-[collapsible=icon]:w-[calc(var(--sidebar-width-icon)_+_(--spacing(4))_+_2px)]'
					: 'group-data-[collapsible=icon]:w-(--sidebar-width-icon) group-data-[side=left]:border-e group-data-[side=right]:border-s',
				className
			)}
			{...restProps}
		>
			<div
				data-sidebar="sidebar"
				data-slot="sidebar-inner"
				class="flex size-full flex-col bg-nav group-data-[variant=floating]:rounded-item group-data-[variant=floating]:shadow-sm group-data-[variant=floating]:ring-1 group-data-[variant=floating]:ring-rule"
			>
				{@render children?.()}
			</div>
		</div>
	</div>
{/if}
