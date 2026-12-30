<script lang="ts">
	import LayoutDashboardIcon from '@lucide/svelte/icons/layout-dashboard';
	import TargetIcon from '@lucide/svelte/icons/target';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { overviewFocus } from './overview-focus.svelte.ts';

	const focus = overviewFocus();
</script>

<div
	class="mode pointer-events-auto relative ml-auto grid grid-cols-2 rounded-control bg-panel p-0.5 ring-1 ring-edge"
	role="group"
	aria-label={m.nav_overview()}
	data-focused={focus.focused}
>
	<Button variant="ghost" size="sm" aria-pressed={!focus.focused} onclick={() => focus.blur()}>
		<LayoutDashboardIcon />{m.overview_view_dashboard()}
	</Button>
	<Button
		variant="ghost"
		size="sm"
		aria-pressed={focus.focused}
		onclick={() => {
			if (!focus.focused) focus.toggle();
		}}
	>
		<TargetIcon />{m.overview_view_bullseye()}
	</Button>
</div>

<style>
	.mode::before {
		content: '';
		position: absolute;
		inset-block: 0;
		inset-inline-start: 0;
		width: 50%;
		background: var(--toolbar);
		border-radius: var(--radius-control);
		box-shadow: inset 0 -2px var(--ink);
		transition: transform var(--motion-base) var(--ease-out);
	}
	.mode[data-focused='true']::before {
		transform: translateX(100%);
	}
	.mode :global(button) {
		position: relative;
		color: var(--ink-3);
	}
	.mode :global(button[aria-pressed='true']) {
		color: var(--ink);
		font-weight: 600;
		background: transparent;
	}
	@media (forced-colors: active) {
		.mode {
			border: 1px solid CanvasText;
		}
		.mode :global(button[aria-pressed='true']) {
			background: Highlight;
			color: HighlightText;
		}
	}
</style>
