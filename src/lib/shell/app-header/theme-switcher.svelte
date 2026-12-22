<script lang="ts">
	/**
	 * The Theme control. It writes the installation-wide setting, so it needs a
	 * Configuration-free page.
	 */
	import { getContext } from 'svelte';
	import MoonIcon from '@lucide/svelte/icons/moon';
	import SunIcon from '@lucide/svelte/icons/sun';
	import { appSettingsContextKey, type AppSettingsContext } from '#lib/shared/app/app-settings.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { Button } from '#lib/components/ui/button/index.ts';
	import IconTip from '#lib/shared/ui/icon-tip.svelte';

	const settings = getContext<AppSettingsContext>(appSettingsContextKey);
	const themeLabel = $derived(
		settings.isDark ? m.shell_switch_to_light() : m.shell_switch_to_dark()
	);
</script>

<IconTip label={themeLabel}>
	{#snippet child({ props })}
		<Button
			{...props}
			data-shell-icon-button
			variant="ghost"
			size="icon"
			class="inline-grid size-9 shrink-0 place-items-center p-0 coarse:size-11"
			aria-label={themeLabel}
			aria-pressed={settings.isDark}
			onclick={() => void settings.update({ theme: settings.isDark ? 'light' : 'dark' })}
		>
			{#if settings.isDark}
				<SunIcon class="size-[1.125rem]" strokeWidth={1.75} />
			{:else}
				<MoonIcon class="size-[1.125rem]" strokeWidth={1.75} />
			{/if}
		</Button>
	{/snippet}
</IconTip>
