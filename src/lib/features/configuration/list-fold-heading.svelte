<script lang="ts">
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { tick } from 'svelte';
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import { m } from '#lib/paraglide/messages.js';
	import OutlineCount from './outline-count.svelte';

	/**
	 * A value list's pinned heading: the title folds the list, and the summary is how many
	 * distinct Workers hold at least one of its values.
	 */
	type Props = {
		title: string;
		open: boolean;
		/** The id of the folded region. */
		controls: string;
		holders: number;
		onToggle: () => void;
	};

	let { title, open, controls, holders, onToggle }: Props = $props();
</script>

<div class="sticky top-0 z-10 -mx-6 flex items-center gap-2 bg-panel px-6 pt-4">
	<h2 class="section-title min-w-0 flex-1">
		<button
			type="button"
			class="-ms-2 flex min-h-8 w-full min-w-0 items-center gap-2 rounded-control px-2 text-left transition-colors hover:bg-hover focus-visible:ring-2 focus-visible:ring-focus max-md:min-h-tap max-md:min-w-tap coarse:min-h-tap"
			aria-expanded={open}
			aria-controls={open ? controls : undefined}
			aria-label={m.configuration_list_toggle({ name: title })}
			onclick={() => {
				const opening = !open;
				onToggle();
				if (opening)
					void tick().then(() => {
						const section = document.getElementById(controls)?.closest('section');
						const viewport = section?.closest('[data-scroll-viewport]');
						if (!section || !viewport) return;
						const offset =
							section.getBoundingClientRect().top - viewport.getBoundingClientRect().top;
						if (offset > viewport.clientHeight / 2 || offset < 0)
							viewport.scrollBy({
								top: offset - 16,
								behavior: reducedMotion() ? 'auto' : 'smooth'
							});
					});
			}}
		>
			<span class="flex size-6 shrink-0 items-center justify-center" aria-hidden="true">
				<ChevronDownIcon
					class={`size-4 text-ink-3 transition-transform duration-(--motion-base) ease-out motion-reduce:transition-none ${open ? '' : '-rotate-90'}`}
				/>
			</span>
			<span>{title}</span>
		</button>
	</h2>
	<div class="w-14 shrink-0" data-testid="list-holders">
		<OutlineCount testId="list-worker-count" count={holders} />
	</div>
</div>
