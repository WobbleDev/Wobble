<script lang="ts">
	import LayoutDashboardIcon from '@lucide/svelte/icons/layout-dashboard';
	import TargetIcon from '@lucide/svelte/icons/target';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { overviewFocus } from './overview-focus.svelte.ts';

	const focus = overviewFocus();
</script>

<div
	class="mode pointer-events-auto relative ml-auto grid grid-cols-2 rounded-control bg-inset p-0.5"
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
		inset-block: 0.125rem;
		inset-inline-start: 0.125rem;
		width: calc(50% - 0.125rem);
		background: var(--panel);
		border-radius: calc(var(--radius-control) - 1px);
		box-shadow: 0 1px 3px color-mix(in srgb, var(--ink) 14%, transparent);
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
</style>
