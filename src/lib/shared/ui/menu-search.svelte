<script lang="ts">
	/**
	 * Shared sticky search field for menus, popovers, and searchable lists.
	 * Positions with an 8px inset, 32px minimum height, 16px leading magnifier,
	 * and a trailing 28px clear target. Escape with text clears once and keeps
	 * focus in the input; Escape when empty bubbles to close the owning surface.
	 */
	import SearchIcon from '@lucide/svelte/icons/search';
	import XIcon from '@lucide/svelte/icons/x';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { cn } from '#lib/utils.ts';

	type Props = {
		label: string;
		value?: string;
		disabled?: boolean;
		clearLabel?: string;
		/** When inside a menu with typeahead, stop character keys from stealing focus. */
		stopTypeahead?: boolean;
		class?: string;
	};

	let {
		label,
		value = $bindable(''),
		disabled = false,
		clearLabel = m.common_clear(),
		stopTypeahead = false,
		class: className
	}: Props = $props();

	let inputEl = $state<HTMLInputElement | null>(null);

	function clear() {
		value = '';
		inputEl?.focus();
	}

	function handleKeydown(event: KeyboardEvent) {
		if (event.isComposing) return;
		if (event.key === 'Escape') {
			if (value.length > 0) {
				event.preventDefault();
				event.stopPropagation();
				clear();
			}
			return;
		}
		if (
			stopTypeahead &&
			event.key !== 'ArrowDown' &&
			event.key !== 'ArrowUp' &&
			event.key !== 'Tab'
		) {
			event.stopPropagation();
		}
	}
</script>

<div
	data-slot="menu-search"
	class={cn('sticky top-0 z-10 border-b border-rule bg-panel p-2', className)}
>
	<div class="relative flex items-center">
		<SearchIcon
			aria-hidden="true"
			class="pointer-events-none absolute start-2.5 size-4 text-ink-3"
		/>
		<Input
			bind:ref={inputEl}
			type="search"
			aria-label={label}
			placeholder={label}
			{disabled}
			bind:value
			onkeydown={handleKeydown}
			class={cn(
				'min-h-tap ps-8 md:min-h-8 coarse:min-h-tap [&::-webkit-search-cancel-button]:hidden',
				value.length > 0 ? 'pe-12 md:pe-8 coarse:pe-12' : 'pe-2.5'
			)}
		/>
		{#if value.length > 0 && !disabled}
			<button
				type="button"
				aria-label={clearLabel}
				onclick={clear}
				class="absolute end-0.5 grid size-tap place-items-center rounded-item text-ink-3 transition-colors duration-(--motion-immediate) ease-(--ease-out) hover:bg-hover hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-0 focus-visible:outline-focus focus-visible:outline-solid md:size-7 coarse:size-tap"
			>
				<XIcon class="size-3.5" />
			</button>
		{/if}
	</div>
</div>
