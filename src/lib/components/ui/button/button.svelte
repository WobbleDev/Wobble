<script lang="ts" module>
	import { type VariantProps, tv } from 'tailwind-variants';
	import { cn, type WithElementRef } from '#lib/utils.ts';
	import type { HTMLAnchorAttributes, HTMLButtonAttributes } from 'svelte/elements';

	const destructiveFocus =
		'focus-visible:ring-state-error/20 dark:focus-visible:ring-state-error/40 focus-visible:border-state-error/40';

	export const buttonVariants = tv({
		base: "focus-visible:border-focus focus-visible:ring-focus aria-invalid:ring-state-error/20 dark:aria-invalid:ring-state-error/40 aria-invalid:border-state-error rounded-control border border-transparent bg-clip-padding text-sm font-medium tracking-[-0.01em] focus-visible:ring-0 focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid focus-visible:outline-focus aria-invalid:ring-3 data-[pressed]:not-aria-[haspopup]:[transform:translateY(1px)] [&_svg:not([class*='size-'])]:size-4 group/button inline-flex shrink-0 items-center justify-center whitespace-nowrap transition-[background-color,border-color,color,transform] duration-(--motion-immediate) ease-(--ease-out) outline-none select-none disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0",
		variants: {
			tapTarget: {
				regular: 'min-h-tap md:min-h-9',
				compact: 'min-h-tap md:min-h-8',
				control: 'min-h-tap md:min-h-(--control-h)',
				wideCompact: 'min-h-tap lg:min-h-8'
			},
			variant: {
				default: 'bg-action text-on-action hover:bg-action-hover',
				outline: 'border-rule-strong bg-panel hover:bg-hover aria-expanded:bg-hover',
				secondary: 'bg-inset text-ink hover:bg-hover aria-expanded:bg-hover',
				ghost: 'hover:bg-hover hover:text-ink aria-expanded:bg-hover aria-expanded:text-ink',
				destructive: [
					'bg-state-error/10 hover:bg-state-error/20 text-state-error',
					destructiveFocus
				],
				solidDestructive: [
					'bg-state-error text-on-action hover:bg-state-error/90',
					destructiveFocus
				],
				link: 'text-action underline-offset-4 hover:underline'
			},
			size: {
				default:
					'h-9 gap-1.5 px-3 has-data-[icon=inline-end]:pr-2.5 has-data-[icon=inline-start]:pl-2.5',
				xs: "h-6 gap-1 px-2.5 text-xs has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2 [&_svg:not([class*='size-'])]:size-3",
				sm: 'h-8 gap-1 px-3 has-data-[icon=inline-end]:pr-2 has-data-[icon=inline-start]:pl-2',
				lg: 'h-10 gap-1.5 px-4 has-data-[icon=inline-end]:pr-3 has-data-[icon=inline-start]:pl-3',
				icon: 'size-9',
				'icon-xs': "size-6 [&_svg:not([class*='size-'])]:size-3",
				'icon-sm': 'size-8',
				'icon-lg': 'size-10'
			}
		},
		defaultVariants: {
			variant: 'default',
			size: 'default'
		}
	});

	export type ButtonVariant = VariantProps<typeof buttonVariants>['variant'];
	export type ButtonTarget = VariantProps<typeof buttonVariants>['tapTarget'];
	export type ButtonSize = VariantProps<typeof buttonVariants>['size'];

	export type ButtonProps = WithElementRef<HTMLButtonAttributes> &
		WithElementRef<HTMLAnchorAttributes> & {
			variant?: ButtonVariant;
			size?: ButtonSize;
			tapTarget?: ButtonTarget;
		};
</script>

<script lang="ts">
	let {
		class: className,
		variant = 'default',
		size = 'default',
		tapTarget,
		ref = $bindable(null),
		href = undefined,
		type = 'button',
		disabled,
		onpointerdown,
		onpointerup,
		onpointercancel,
		onpointerleave,
		onblur,
		onkeydown,
		onkeyup,
		children,
		...restProps
	}: ButtonProps = $props();

	let pressed = $state(false);

	$effect(() => {
		if (disabled) pressed = false;
	});

	function handlePointerDown(event: PointerEvent) {
		if (!disabled && event.button === 0) pressed = true;
		onpointerdown?.(event as never);
	}

	function handlePointerUp(event: PointerEvent) {
		pressed = false;
		onpointerup?.(event as never);
	}

	function handlePointerCancel(event: PointerEvent) {
		pressed = false;
		onpointercancel?.(event as never);
	}

	function handlePointerLeave(event: PointerEvent) {
		pressed = false;
		onpointerleave?.(event as never);
	}

	function handleBlur(event: FocusEvent) {
		pressed = false;
		onblur?.(event as never);
	}

	function handleKeyDown(event: KeyboardEvent) {
		if (!disabled && !event.repeat && (event.key === 'Enter' || (!href && event.key === ' '))) {
			pressed = true;
		}
		onkeydown?.(event as never);
	}

	function handleKeyUp(event: KeyboardEvent) {
		if (event.key === 'Enter' || event.key === ' ') pressed = false;
		onkeyup?.(event as never);
	}
</script>

{#if href}
	<!-- Callers pass already-resolved URLs (e.g. resolve('/workers'), firstWorkerHref());
	     re-resolving here would double-prefix base paths and drop query strings. -->
	<!-- eslint-disable svelte/no-navigation-without-resolve -->
	<a
		bind:this={ref}
		data-slot="button"
		data-pressed={pressed ? '' : undefined}
		class={cn(buttonVariants({ variant, size, tapTarget }), className)}
		href={disabled ? undefined : href}
		aria-disabled={disabled}
		role={disabled ? 'link' : undefined}
		tabindex={disabled ? -1 : undefined}
		onpointerdown={handlePointerDown}
		onpointerup={handlePointerUp}
		onpointercancel={handlePointerCancel}
		onpointerleave={handlePointerLeave}
		onblur={handleBlur}
		onkeydown={handleKeyDown}
		onkeyup={handleKeyUp}
		{...restProps}
	>
		{@render children?.()}
	</a>
	<!-- eslint-enable svelte/no-navigation-without-resolve -->
{:else}
	<button
		bind:this={ref}
		data-slot="button"
		data-pressed={pressed ? '' : undefined}
		class={cn(buttonVariants({ variant, size, tapTarget }), className)}
		{type}
		{disabled}
		onpointerdown={handlePointerDown}
		onpointerup={handlePointerUp}
		onpointercancel={handlePointerCancel}
		onpointerleave={handlePointerLeave}
		onblur={handleBlur}
		onkeydown={handleKeyDown}
		onkeyup={handleKeyUp}
		{...restProps}
	>
		{@render children?.()}
	</button>
{/if}
