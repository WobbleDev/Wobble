<script lang="ts">
	import { resolve } from '$app/paths';
	/**
	 * The top bar: the breadcrumbs, and the contact import.
	 *
	 * The Worksite mutation actions live on the data views only — Overview,
	 * Workers, Mapping — while theme and navigation stay shared everywhere.
	 */
	import { getContext } from 'svelte';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { page } from '$app/state';
	import MenuIcon from '@lucide/svelte/icons/menu';
	import UploadIcon from '@lucide/svelte/icons/upload';
	import * as Popover from '#lib/components/ui/popover/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Sidebar from '#lib/components/ui/sidebar/index.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { syncDotClass, syncDotTone } from '#lib/shared/sync/status-summary.ts';
	import IconTip from '#lib/shared/ui/icon-tip.svelte';
	import AppBreadcrumbs from './app-breadcrumbs.svelte';
	import ContactCsvImportDialog from '../../features/workers/contact-import/contact-csv-import-dialog.svelte';
	import ThemeSwitcher from './theme-switcher.svelte';
	import { cn } from '#lib/utils.ts';

	let {
		worksite,
		importInPage = false,
		class: className
	}: {
		worksite: Worksite | null;
		importInPage?: boolean;
		class?: string;
	} = $props();
	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const rail = Sidebar.useSidebar();
	/** Import contacts mutates the Worksite, so it stands on the
	    data views and nowhere else. */
	const isDataView = $derived(['/overview', '/workers', '/mapping'].includes(page.url.pathname));
	const showSyncPill = $derived(Boolean(sync.status && sync.status.mode !== 'off'));
	let importOpen = $state(false);
</script>

<header
	data-tauri-drag-region
	class={cn(
		'grid min-h-14 grid-cols-[auto_minmax(0,1fr)_auto] items-center gap-x-2 gap-y-2 px-3 py-2 lg:flex lg:h-14 lg:justify-start lg:py-0 lg:pr-4 lg:pl-(--shell-title-lead)',
		className
	)}
>
	<div
		data-tauri-drag-region
		class="pointer-events-auto col-span-2 row-start-1 flex min-w-0 items-center gap-2 lg:order-1 lg:col-auto"
	>
		<IconTip label={m.shell_open_navigation()}>
			{#snippet child({ props })}
				<Button
					{...props}
					data-nav-menu-trigger
					data-shell-icon-button
					variant="ghost"
					size="icon"
					class="inline-grid size-11 min-h-tap min-w-tap shrink-0 place-items-center p-0 lg:hidden coarse:size-tap"
					aria-label={m.shell_open_navigation()}
					aria-expanded={rail.openMobile}
					onclick={() => rail.toggle()}
				>
					<MenuIcon class="size-[1.125rem]" strokeWidth={1.75} />
				</Button>
			{/snippet}
		</IconTip>
		<div data-tauri-drag-region class="min-w-0 flex-1">
			<AppBreadcrumbs />
		</div>
	</div>
	{#if showSyncPill && sync.status}
		<div
			data-tauri-drag-region
			class="pointer-events-auto col-span-3 row-start-2 flex min-w-0 items-center lg:order-2 lg:col-auto lg:row-auto lg:ml-auto"
		>
			<Popover.Root>
				<Popover.Trigger
					data-mobile-sync-pill
					class="min-h-tap max-w-full rounded-control border border-rule-strong bg-panel px-2 py-1 text-left text-xs font-medium whitespace-normal text-ink-2 hover:bg-hover aria-expanded:bg-hover lg:min-h-8 coarse:min-h-tap"
				>
					<span
						class="inline-block size-2 rounded-full {syncDotClass(syncDotTone(sync.status))}"
						aria-hidden="true"
					></span>
					{sync.label}
				</Popover.Trigger>
				<Popover.Content align="end" class="grid gap-2 text-sm">
					<strong>{m.sync_count(sync.counts)}</strong>
					<p>{m.sync_queue({ count: sync.status.queued })}</p>
					<p>{m.sync_confirmed({ time: sync.time(sync.status.confirmedAt) })}</p>
					{#if sync.status.mode === 'always_available_dropbox'}<p>
							{m.sync_upload_time({ time: sync.time(sync.status.uploadedAt) })}
						</p>{/if}
					{#if sync.notice}<p>{sync.notice}</p>{/if}
					<a
						class="inline-flex min-h-tap items-center underline lg:min-h-0 coarse:min-h-tap"
						href={resolve('/configuration#sync')}
					>
						{m.sync_title()}
					</a>
				</Popover.Content>
			</Popover.Root>
		</div>
	{/if}
	<div
		data-tauri-drag-region
		class={cn(
			'pointer-events-auto col-start-3 row-start-1 flex shrink-0 items-center gap-1 lg:order-3 lg:col-auto lg:row-auto lg:gap-2',
			!showSyncPill && 'lg:ml-auto'
		)}
	>
		{#if worksite && isDataView && !importInPage}
			<IconTip label={m.shell_import_contacts()}>
				{#snippet child({ props })}
					<Button
						{...props}
						data-shell-icon-button
						variant="ghost"
						size="sm"
						class="inline-grid size-11 min-h-tap min-w-tap shrink-0 place-items-center p-0 text-[0.8125rem] whitespace-nowrap text-ink-3 lg:inline-flex lg:h-9 lg:min-h-0 lg:w-auto lg:min-w-0 lg:px-3 coarse:lg:min-h-tap"
						aria-label={m.shell_import_contacts()}
						onclick={() => (importOpen = true)}
					>
						<UploadIcon
							data-icon="inline-start"
							class="size-[1.125rem] lg:size-4"
							strokeWidth={1.75}
						/>
						<span class="hidden lg:inline">{m.shell_import_contacts()}</span>
					</Button>
				{/snippet}
			</IconTip>
		{/if}
		<ThemeSwitcher />
	</div>
</header>

{#if importOpen}
	<ContactCsvImportDialog bind:open={importOpen} />
{/if}
