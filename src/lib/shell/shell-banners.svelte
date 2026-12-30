<script lang="ts">
	import { resolve } from '$app/paths';
	import { m } from '#lib/paraglide/messages.js';
	import type { AppSettingsContext } from '#lib/shared/app/app-settings.ts';

	let {
		syncNotice,
		settings,
		backupFailed
	}: {
		syncNotice: string | null | undefined;
		settings: AppSettingsContext;
		backupFailed: boolean;
	} = $props();
</script>

{#if syncNotice}
	<div
		role="alert"
		class="pointer-events-auto relative z-[4] flex flex-wrap items-center justify-between gap-3 border-y border-rule bg-inset px-6 py-2 text-sm font-medium text-state-error"
	>
		{syncNotice}
		<a
			class="inline-flex min-h-tap shrink-0 items-center underline md:min-h-0 coarse:min-h-tap"
			href={resolve('/configuration#sync')}
		>
			{m.sync_title()}
		</a>
	</div>
{/if}
{#if settings.saveError}
	<p
		role="alert"
		class="pointer-events-auto relative z-[4] bg-inset px-4 py-2 text-sm text-state-error lg:px-6"
	>
		{settings.saveError}
	</p>
{:else if settings.syncError}
	<p
		role="status"
		class="pointer-events-auto relative z-[4] bg-inset px-4 py-2 text-sm text-ink-2 lg:px-6"
	>
		{m.shell_settings_stale()}
	</p>
{/if}
{#if backupFailed}
	<p
		role="alert"
		class="pointer-events-auto relative z-[4] bg-inset px-4 py-2 text-sm text-state-error lg:px-6"
	>
		{m.shell_auto_backup_failed()}
	</p>
{/if}
