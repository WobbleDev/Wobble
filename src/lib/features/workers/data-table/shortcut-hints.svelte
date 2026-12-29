<script lang="ts">
	/** The footer's keyboard hints, following what has focus without intercepting keys. */
	import { tick } from 'svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { selectShortcutHints } from './shortcut-hints.ts';

	let { hasSelection }: { hasSelection: boolean } = $props();

	// 4.10: track focus context for the footer shortcut hints without intercepting keys.
	let hintFocus = $state<{
		modalOrComposing: boolean;
		resizeHandleFocused: boolean;
		headerFocused: boolean;
		gridFocused: boolean;
	}>({
		modalOrComposing: false,
		resizeHandleFocused: false,
		headerFocused: false,
		gridFocused: false
	});

	const platformModifier =
		typeof navigator !== 'undefined' && /Mac|iPhone|iPad/i.test(navigator.userAgent) ? '⌘' : 'Ctrl';

	function updateHintFocus(target: EventTarget | null) {
		const el = target instanceof Element ? target : null;
		const composing = Boolean(
			el && el.closest('input, textarea, select, [contenteditable="true"], [role="combobox"]')
		);
		const modal = Boolean(el && el.closest('[role="dialog"], [role="alertdialog"]'));
		hintFocus = {
			modalOrComposing: modal || composing,
			resizeHandleFocused: Boolean(el?.closest('.resize-handle')),
			headerFocused: Boolean(el?.closest('thead th')),
			gridFocused: Boolean(el?.closest('tbody td[data-column-id]'))
		};
	}

	$effect(() => {
		const onFocusIn = (event: FocusEvent) => updateHintFocus(event.target);
		const onFocusOut = () => {
			void tick().then(() => updateHintFocus(document.activeElement));
		};
		document.addEventListener('focusin', onFocusIn);
		document.addEventListener('focusout', onFocusOut);
		return () => {
			document.removeEventListener('focusin', onFocusIn);
			document.removeEventListener('focusout', onFocusOut);
		};
	});

	const activeShortcutHints = $derived(
		selectShortcutHints(
			{
				...hintFocus,
				hasSelection
			},
			{
				clearSelection: m.workers_clear_selection(),
				resize: m.workers_shortcut_resize(),
				resetWidth: m.workers_shortcut_reset_width(),
				moveColumn: m.workers_shortcut_move_column(),
				move: m.workers_shortcut_move(),
				select: m.workers_shortcut_select(),
				extend: m.workers_shortcut_extend(),
				find: m.workers_search_name(),
				newWorker: m.workers_new_worker()
			},
			platformModifier
		)
	);
</script>

{#if activeShortcutHints.length > 0}
	<p
		data-testid="shortcut-hint"
		class="hidden h-12 max-h-12 flex-1 items-center gap-x-4 overflow-hidden border-t border-rule px-4 py-1 text-xs whitespace-nowrap text-ink-3 lg:flex lg:pe-[calc(1rem+var(--workers-card-space))]"
	>
		{#each activeShortcutHints as hint (hint.id)}
			<span class="inline-flex shrink-0 items-center gap-1.5 whitespace-nowrap">
				<kbd
					class="inline-flex h-5 items-center rounded-sm border border-rule bg-inset px-1 font-mono text-[0.6875rem] leading-none text-ink"
				>
					{hint.keys}
				</kbd><span>{hint.label}</span>
			</span>
		{/each}
	</p>
{/if}

<style>
	[data-testid='shortcut-hint'] {
		animation: actions-in var(--motion-base) var(--ease-out);
	}
	@keyframes actions-in {
		from {
			translate: 0 -3px;
			opacity: 0.45;
		}
	}
</style>
