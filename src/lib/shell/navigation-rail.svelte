<script lang="ts">
	/**
	 * The Worksite switcher and the view navigation. It warns before switching away from
	 * unsaved Configuration changes.
	 */
	import { getContext } from 'svelte';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { withQuery } from '#lib/shared/app/navigation.ts';
	import ChevronDown from '@lucide/svelte/icons/chevron-down';
	import Check from '@lucide/svelte/icons/check';
	import LayoutDashboard from '@lucide/svelte/icons/layout-dashboard';
	import UserGroup from '@lucide/svelte/icons/user-group';
	import Network from '@lucide/svelte/icons/network';
	import Columns3cog from '@lucide/svelte/icons/columns-3-cog';
	import SettingsIcon from '@lucide/svelte/icons/settings';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as DropdownMenu from '#lib/components/ui/dropdown-menu/index.ts';
	import * as Sidebar from '#lib/components/ui/sidebar/index.ts';
	import { getUnsavedChanges } from '#lib/shared/app/unsaved-changes.svelte.ts';
	import { worksiteSyncKey, type WorksiteSync } from '#lib/shared/app/worksite-sync.svelte.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { createNavigationMarker } from '#lib/shell/navigation-marker.svelte.ts';
	import { scrollToSection } from '#lib/shared/sync/scroll-to-section.ts';
	import {
		switcherSyncSubtitle,
		syncDotClass,
		syncDotTone
	} from '#lib/shared/sync/status-summary.ts';
	import {
		joinDialogHostKey,
		type JoinDialogHost
	} from '#lib/shared/sync/join-dialog-host.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { appliedLocale } from '#lib/i18n/locale.ts';
	import type { Worksite } from '#lib/domain-vocabulary.ts';
	import {
		createWorksite as createWorksiteRequest,
		getWorksiteCounts
	} from '#lib/client/worksite-api.ts';
	import {
		readStoredActiveWorksiteId,
		storeActiveWorksiteId
	} from '#lib/client/active-worksite-storage.ts';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';

	let { worksite, worksites }: { worksite: Worksite | null; worksites: readonly Worksite[] } =
		$props();
	const unsavedChanges = getUnsavedChanges();
	const activeWorksite = getActiveWorksite();
	const sync = getContext<WorksiteSync>(worksiteSyncKey);
	const joinHost = getContext<JoinDialogHost>(joinDialogHostKey);
	const rail = Sidebar.useSidebar();
	let isPending = $state(false);
	let errorMessage = $state('');
	let switcherButton = $state<HTMLButtonElement | null>(null);
	const syncLabel = $derived(sync.label);
	const tone = $derived(sync.failed ? 'warning' : syncDotTone(sync.status));
	const syncToneClass = $derived(syncDotClass(tone));
	/** Worker counts by Worksite id, read from one grouped query each time the menu opens. */
	const countsId = $props.id();
	let counts = $state<Record<string, number>>({});

	async function loadCounts(open: boolean) {
		if (!open) return;
		try {
			counts = await getWorksiteCounts();
		} catch {
			counts = {};
		}
	}

	/* Ids, not labels, key the lists: a translated label is display text and must never
	   become an identity. */
	const groups = $derived([
		{
			id: 'views',
			label: m.nav_views(),
			items: [
				{
					id: 'overview',
					title: m.nav_overview(),
					url: '/overview' as const,
					icon: LayoutDashboard
				},
				{ id: 'workers', title: m.nav_workers(), url: '/workers' as const, icon: UserGroup },
				{ id: 'mapping', title: m.nav_mapping(), url: '/mapping' as const, icon: Network }
			]
		}
	]);

	/* Configuration belongs to the Worksite; Settings is installation-wide. The footer
	   says so as two labelled groups rather than one undifferentiated list. */
	const footerGroups = $derived([
		{
			id: 'worksite',
			label: m.nav_group_worksite(),
			items: [
				{
					id: 'configuration',
					title: m.nav_configuration(),
					url: '/configuration' as const,
					icon: Columns3cog
				}
			]
		},
		{
			id: 'this-computer',
			label: m.nav_group_this_computer(),
			items: [
				{
					id: 'settings',
					title: m.nav_settings(),
					url: '/settings' as const,
					icon: SettingsIcon
				}
			]
		}
	]);

	async function switchWorksite(id: string) {
		isPending = true;
		errorMessage = '';

		try {
			await activeWorksite.open(id, { goto: resolve('/overview') });
		} catch {
			errorMessage = m.nav_switch_failed();
		} finally {
			isPending = false;
		}
	}

	function requestWorksiteSwitch(target: Worksite) {
		// Choosing the Worksite already active is not a switch: nothing to guard,
		// reload or navigate to.
		if (target.id === worksite?.id) return;

		// The shared guard owns the prompt, so a switch and a nav link cannot each
		// raise their own — and the switch itself is just the held intent.
		void unsavedChanges.request({
			title: m.unsaved_title(),
			description: m.unsaved_switch_worksite({ name: target.name }),
			confirmLabel: m.unsaved_discard_and_switch(),
			run: () => switchWorksite(target.id)
		});
	}

	function requestJoin() {
		const trigger = switcherButton;
		void unsavedChanges.request({
			title: m.unsaved_title(),
			description: m.unsaved_join_worksite(),
			confirmLabel: m.unsaved_discard_and_join(),
			run: () => {
				joinHost.request('join', trigger);
			}
		});
	}

	function syncHref() {
		return resolve('/configuration#sync');
	}

	function followSyncLink(event: MouseEvent) {
		if (page.url.pathname === '/configuration') {
			event.preventDefault();
			scrollToSection('sync', { reducedMotion: reducedMotion(), highlight: true });
		}
		rail.setOpenMobile(false);
	}

	const activePath = $derived(page.url.pathname);
	const viewsMarker = createNavigationMarker(() => ({
		activeId: groups[0]?.items.find((item) => item.url === activePath)?.id ?? null,
		reducedMotion: reducedMotion()
	}));
	const worksiteMarker = createNavigationMarker(() => ({
		activeId: footerGroups[0]?.items.find((item) => item.url === activePath)?.id ?? null,
		reducedMotion: reducedMotion()
	}));
	const computerMarker = createNavigationMarker(() => ({
		activeId: footerGroups[1]?.items.find((item) => item.url === activePath)?.id ?? null,
		reducedMotion: reducedMotion()
	}));
	const footerMarkers = [worksiteMarker, computerMarker];

	$effect(() => {
		void activePath;
		viewsMarker.sync();
		worksiteMarker.sync();
		computerMarker.sync();
	});

	$effect(() => {
		void rail.openMobile;
		viewsMarker.placeImmediately();
		worksiteMarker.placeImmediately();
		computerMarker.placeImmediately();
	});

	function requestWorksiteCreation() {
		void unsavedChanges.request({
			title: m.unsaved_title(),
			description: m.unsaved_create_worksite(),
			confirmLabel: m.unsaved_discard_and_create(),
			run: () => createWorksite()
		});
	}

	async function createWorksite() {
		isPending = true;
		errorMessage = '';

		const shown = readStoredActiveWorksiteId();
		let created: string | undefined;
		try {
			created = await createWorksiteRequest(appliedLocale());
			await activeWorksite.open(created, {
				goto: withQuery(resolve('/overview'), { setup: '1' })
			});
		} catch {
			errorMessage = created === undefined ? m.nav_create_failed() : m.nav_switch_failed();
			// Creating remembers the new Worksite at once. If it could not be shown, edits to the
			// one still on screen must keep going to that one.
			if (created !== undefined && readStoredActiveWorksiteId() === created) {
				storeActiveWorksiteId(shown);
			}
		} finally {
			isPending = false;
		}
	}
</script>

<!-- lg:p-[0.875rem] is the rail's outer margin on all four sides. It is padding
     inside the fixed column rather than a CSS margin, so it comes out of the
     card's width and height — --sidebar-width in +layout.svelte is the column,
     and the two are sized together to leave the card 13.25rem. lg: keeps it off
     the mobile drawer, which is meant to sit flush to the window. -->
<Sidebar.Root
	data-tauri-drag-region
	variant="floating"
	class="lg:p-[0.875rem]"
	role="navigation"
	aria-label={m.nav_worksite()}
>
	<Sidebar.Content>
		<Sidebar.Group>
			<Sidebar.Header class="pt-11">
				<!-- The product name is the one thing in the rail that is not a
				     control; it is set as a wordmark rather than as body copy. -->
				<p class="px-1 text-lg font-semibold tracking-headline text-ink">{m.app_name()}</p>
				<DropdownMenu.Root onOpenChange={loadCounts}>
					<DropdownMenu.Trigger>
						{#snippet child({ props })}
							<Button
								{...props}
								bind:ref={switcherButton}
								data-worksite-trigger
								variant="outline"
								class="min-h-tap w-full justify-between bg-transparent text-sidebar-foreground hover:bg-sidebar-accent hover:text-sidebar-accent-foreground lg:min-h-9"
								aria-label={worksite
									? m.nav_active_worksite({ name: worksite.name })
									: m.nav_select_worksite()}
								title={worksite?.name}
								disabled={isPending}
							>
								<span class="truncate">{worksite?.name ?? m.nav_select_worksite()}</span>
								<ChevronDown />
							</Button>
						{/snippet}
					</DropdownMenu.Trigger>
					<DropdownMenu.Content align="start">
						<DropdownMenu.Label>{m.nav_worksites()}</DropdownMenu.Label>
						{#each worksites as item (item.id)}
							{@const summary = sync.account?.worksites.find(
								(entry) => entry.worksiteId === item.id
							)}
							{@const subtitleId = `${countsId}-${item.id}-sync`}
							<DropdownMenu.Item
								onSelect={() => requestWorksiteSwitch(item)}
								disabled={isPending}
								aria-label={item.name}
								aria-describedby={[
									summary ? subtitleId : '',
									item.id in counts ? `${countsId}-${item.id}` : ''
								]
									.filter(Boolean)
									.join(' ') || undefined}
								class={item.id === worksite?.id ? 'bg-inset font-semibold' : undefined}
							>
								<span class="flex min-w-0 flex-1 flex-col gap-0.5">
									<span class="min-w-0 truncate" title={item.name}>{item.name}</span>
									{#if summary}
										<span
											id={subtitleId}
											class="truncate text-xs font-normal text-ink-3"
											data-worksite-sync-subtitle>{switcherSyncSubtitle(summary)}</span
										>
									{/if}
								</span>
								{#if item.id in counts}
									<span
										id="{countsId}-{item.id}"
										aria-hidden="true"
										class="num ml-auto text-ink-3"
										data-worksite-count>{counts[item.id]}</span
									>
								{/if}
								{#if item.id === worksite?.id}
									<Check class={item.id in counts ? '' : 'ml-auto'} />
								{/if}
							</DropdownMenu.Item>
						{/each}
						<DropdownMenu.Separator />
						<DropdownMenu.Item onSelect={requestWorksiteCreation} disabled={isPending}>
							{m.nav_new_worksite()}
						</DropdownMenu.Item>
						<DropdownMenu.Item onSelect={requestJoin} disabled={isPending}>
							{m.sync_join_action()}
						</DropdownMenu.Item>
					</DropdownMenu.Content>
				</DropdownMenu.Root>
				{#if worksite}
					<a
						href={syncHref()}
						onclick={followSyncLink}
						data-rail-sync-status
						data-tone={tone}
						class="flex min-h-tap min-w-0 items-center gap-2 rounded-control px-2 py-1 text-sm text-ink-2 transition-colors hover:bg-hover hover:text-ink focus-visible:outline-2 focus-visible:outline-ring lg:min-h-8"
						class:font-semibold={tone === 'warning' || tone === 'error'}
						class:bg-inset={tone === 'warning' || tone === 'error'}
						title={syncLabel}
					>
						<span class="size-2 shrink-0 rounded-full {syncToneClass}" aria-hidden="true"></span>
						<span class="min-w-0 wrap-anywhere">{syncLabel}</span>
					</a>
				{/if}
				{#if errorMessage}
					<p role="alert" class="text-sm text-destructive">{errorMessage}</p>
				{/if}
			</Sidebar.Header>
		</Sidebar.Group>
		{#each groups as group (group.id)}
			<Sidebar.Group>
				<Sidebar.GroupLabel>{group.label}</Sidebar.GroupLabel>
				<Sidebar.GroupContent>
					<Sidebar.Menu
						data-views-menu
						data-nav-group-list
						data-current={group.items.some((item) => page.url.pathname === item.url)}
						{@attach viewsMarker.attachList}
					>
						<span aria-hidden="true" data-nav-marker {@attach viewsMarker.attachMarker}></span>
						{#each group.items as item (item.id)}
							<Sidebar.MenuItem data-nav-item-id={item.id}>
								<Sidebar.MenuButton
									isActive={page.url.pathname === item.url}
									class="min-h-tap lg:min-h-9"
								>
									{#snippet child({ props })}
										<a
											href={resolve(item.url)}
											{...props}
											aria-current={page.url.pathname === item.url ? 'page' : undefined}
											onclick={() => rail.setOpenMobile(false)}
										>
											<item.icon class="size-4 shrink-0" strokeWidth={1.75} />
											<span>{item.title}</span>
										</a>
									{/snippet}
								</Sidebar.MenuButton>
							</Sidebar.MenuItem>
						{/each}
					</Sidebar.Menu>
				</Sidebar.GroupContent>
			</Sidebar.Group>
		{/each}
	</Sidebar.Content>
	<!-- The footer owns the outer spacing, including the inset its rule is painted in.
	     The groups add none of their own, so the rule, labels and links line up with the
	     Views group and keep the footer's bottom padding. -->
	<Sidebar.Footer>
		{#each footerGroups as group, groupIndex (group.id)}
			{@const marker = footerMarkers[groupIndex]}
			<Sidebar.Group class="p-0">
				<Sidebar.GroupLabel>{group.label}</Sidebar.GroupLabel>
				<Sidebar.GroupContent>
					<Sidebar.Menu data-nav-group-list {@attach marker.attachList}>
						<span aria-hidden="true" data-nav-marker {@attach marker.attachMarker}></span>
						{#each group.items as item (item.id)}
							<Sidebar.MenuItem data-nav-item-id={item.id}>
								<Sidebar.MenuButton
									isActive={page.url.pathname === item.url}
									class="min-h-tap lg:min-h-9"
								>
									{#snippet child({ props })}
										<a
											href={resolve(item.url)}
											{...props}
											aria-current={page.url.pathname === item.url ? 'page' : undefined}
											onclick={() => rail.setOpenMobile(false)}
										>
											<item.icon class="size-4 shrink-0" strokeWidth={1.75} />
											<span>{item.title}</span>
										</a>
									{/snippet}
								</Sidebar.MenuButton>
							</Sidebar.MenuItem>
						{/each}
					</Sidebar.Menu>
				</Sidebar.GroupContent>
			</Sidebar.Group>
		{/each}
	</Sidebar.Footer>
</Sidebar.Root>
