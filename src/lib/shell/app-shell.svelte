<script lang="ts">
	import { settleDraftWrites } from '#lib/client/worker-drafts-api.ts';
	import { resolve } from '$app/paths';
	import { onMount, setContext, tick, untrack } from 'svelte';
	import { appSettingsContextKey } from '#lib/shared/app/app-settings.ts';
	import {
		destroyWindow,
		exitApp,
		onQuitRequested,
		onWindowCloseRequested
	} from '#lib/client/tauri-window.ts';
	import * as Sidebar from '#lib/components/ui/sidebar/index.ts';
	import { createSettingsSync } from '#lib/shell/settings-sync.svelte.ts';
	import {
		autoBackupContextKey,
		createAutoBackup
	} from '#lib/features/settings/auto-backup.svelte.ts';
	import { createShortcutHandler } from '#lib/shell/shortcuts.svelte.ts';
	import NavigationRail from '#lib/shell/navigation-rail.svelte';
	import {
		configurationDraftContextKey,
		type ConfigurationDraftContext
	} from '#lib/features/configuration/configuration-draft-state.svelte.ts';
	import AppHeaderBar from '#lib/shell/app-header/app-header-bar.svelte';
	import UnsavedChangesDialog from '#lib/shared/ui/unsaved-changes-dialog.svelte';
	import {
		UnsavedChanges,
		unsavedChangesContextKey
	} from '#lib/shared/app/unsaved-changes.svelte.ts';
	import BullseyeBase from '#lib/features/overview/bullseye/bullseye-base.svelte';
	import ChartHelp from '#lib/features/overview/chart-help.svelte';
	import { createBullseyeChartBackdrop } from '#lib/features/overview/bullseye-chart-backdrop.svelte.ts';
	import {
		createOverviewFocus,
		setOverviewFocus
	} from '#lib/features/overview/overview-focus.svelte.ts';
	import CommitteeColumn from '#lib/features/overview/committee-column.svelte';
	import OverviewMode from '#lib/features/overview/overview-mode.svelte';
	import OverviewResetZoom from '#lib/features/overview/overview-reset-zoom.svelte';
	import { createFirstWorksiteSetup } from '#lib/features/overview/first-worksite.svelte.ts';
	import {
		createOverviewEntranceAnimationController,
		setOverviewEntranceAnimationController
	} from '#lib/features/overview/overview-entrance-animation.svelte.ts';
	import { IsMobile } from '#lib/hooks/is-mobile.svelte.ts';
	import { PanCapability } from '#lib/hooks/pan-capability.svelte.ts';
	import { afterNavigate, beforeNavigate, goto } from '$app/navigation';
	import { page } from '$app/state';
	import { cn } from '#lib/utils.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import * as Card from '#lib/components/ui/card/index.ts';
	import type { Attachment } from 'svelte/attachments';
	import { scrollFade } from '#lib/shared/app/scroll-fade.ts';
	import PageHeader from '#lib/shell/page-header.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { initializeNativeLocale } from '#lib/client/native-shell.ts';
	import { appliedLocale } from '#lib/i18n/locale.ts';
	import { destinationLabel, routeTitle } from '#lib/i18n/route-copy.ts';
	import { setEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import type { Snippet } from 'svelte';
	import type { WorksiteDataset } from '#lib/shared/app/worksite-dataset.ts';
	import { activeWorksite } from '#lib/shell/active-worksite.ts';
	import { setActiveWorksiteContext } from '#lib/shared/app/active-worksite.ts';
	import { createWorksite } from '#lib/client/worksite-api.ts';
	import { withQuery } from '#lib/shared/app/navigation.ts';

	import { createWorksiteSync, worksiteSyncKey } from '#lib/shared/app/worksite-sync.svelte.ts';
	import {
		createJoinDialogHost,
		joinDialogHostKey
	} from '#lib/shared/sync/join-dialog-host.svelte.ts';
	import JoinWorksiteDialog from '#lib/shared/sync/join-worksite-dialog.svelte';
	import { listenForSync, syncAccount, syncAction, syncStatus } from '#lib/client/sync-api.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { scrollToCurrentHash } from '#lib/shared/sync/scroll-to-section.ts';
	let { children, data }: { children: Snippet; data: WorksiteDataset } = $props();
	const sync = createWorksiteSync({
		active: () => data.worksite?.id ?? '',
		loaded: () => data.worksite?.id ?? '',
		listen: listenForSync,
		status: syncStatus,
		account: syncAccount,
		action: syncAction,
		activate: (id) => activeWorksite.open(id),
		refresh: () => activeWorksite.refresh()
	});
	setActiveWorksiteContext(activeWorksite);
	afterNavigate(() => void activeWorksite.afterNavigation());
	setContext(worksiteSyncKey, sync);
	function restoreJoinFocus(trigger: HTMLElement | null) {
		void tick().then(() => {
			if (joinHost.current !== null) return;
			const active = document.activeElement;
			if (active && active !== document.body && active.isConnected) return;
			if (
				trigger &&
				trigger.isConnected &&
				!('disabled' in trigger && Boolean((trigger as HTMLButtonElement).disabled))
			) {
				trigger.focus({ preventScroll: true });
				return;
			}
			document.getElementById('main-content')?.focus({ preventScroll: true });
		});
	}
	const joinHost = createJoinDialogHost({
		activeWorksiteId: () => data.worksite?.id ?? '',
		progress: sync.joinProgress,
		restoreFocus: restoreJoinFocus
	});
	setContext(joinDialogHostKey, joinHost);
	$effect(() => {
		const id = data.worksite?.id ?? '';
		untrack(() => {
			joinHost.handleActiveWorksiteChange(id);
		});
	});
	$effect(() => {
		const id = data.worksite?.id;
		untrack(() => {
			if (id !== sync.status?.worksiteId) void sync.load();
		});
	});
	$effect(() => {
		const pathname = page.url.pathname;
		const hash = page.url.hash;
		const activeId = data.worksite?.id;
		untrack(() => {
			if (!hash) return;
			void tick().then(() => {
				let frames = 0;
				const attempt = () => {
					void pathname;
					void activeId;
					const id = decodeURIComponent(hash.slice(1));
					const target = document.getElementById(id);
					if (!target && frames < 60) {
						frames += 1;
						requestAnimationFrame(attempt);
						return;
					}
					if (!target) return;
					scrollToCurrentHash({
						reducedMotion: reducedMotion(),
						highlight: hash === '#sync'
					});
				};
				requestAnimationFrame(attempt);
			});
		});
	});
	onMount(sync.start);
	onMount(() => () => joinHost.dispose());
	/* A desktop app has no browser menu. Fields keep theirs (paste, spell check), and
	   so does selected text in a selectable element, so Copy still works. */
	function suppressContextMenu(event: MouseEvent) {
		const target = event.target instanceof Element ? event.target : null;
		if (target?.closest('input, textarea, [contenteditable]')) return;
		const selection = window.getSelection();
		if (selection && !selection.isCollapsed && selection.toString().trim() !== '') {
			const anchor = selection.anchorNode;
			const element = anchor instanceof Element ? anchor : anchor?.parentElement;
			if (element?.closest('[data-selectable], .prose-value, [role="alert"]')) return;
		}
		event.preventDefault();
	}
	const overviewEntranceAnimation = createOverviewEntranceAnimationController(
		untrack(() => data.worksite?.id ?? null)
	);
	setOverviewEntranceAnimationController(overviewEntranceAnimation);
	/* The one gate out of a dirty Configuration draft. It reads the flag from the
	   context below rather than holding a copy, so there is a single answer to
	   "is anything unsaved?" and the guard cannot drift from it. */
	const unsaved = new UnsavedChanges(() => configurationDraft.hasUnsavedChanges);
	const configurationDraft = $state<ConfigurationDraftContext>({ hasUnsavedChanges: false });
	setContext(configurationDraftContextKey, configurationDraft);
	setContext(unsavedChangesContextKey, unsaved);
	// One report bar for the whole install view, so every edit path reports in it.
	const editModel = setEditModel();
	let createdWorksiteId = '';
	const firstWorksite = createFirstWorksiteSetup({
		create: async () => {
			createdWorksiteId = await createWorksite(appliedLocale());
		},
		navigate: () =>
			activeWorksite.open(createdWorksiteId, {
				goto: withQuery(resolve('/overview'), { setup: '1' })
			}),
		createFailedText: () => m.onboarding_create_failed()
	});
	/* /workers is the one route whose panel is the Workers table itself, running
	   full-bleed to its own edge. It shares every route's page gutter, so the
	   breadcrumbs, title and content do not shift when switching views. */
	const edgeToEdge = $derived(page.url.pathname === '/workers');
	const noScrollSurface = $derived(
		page.url.pathname === '/overview' || page.url.pathname === '/mapping'
	);
	/* The one route whose bullseye is a chart backdrop behind the shell, rather than a
	   chart in the page beside the panels. */
	const isOverview = $derived(page.url.pathname === '/overview');
	const isMapping = $derived(page.url.pathname === '/mapping');
	const isMobile = new IsMobile();
	const panCapability = new PanCapability();
	/* The draggable chart backdrop is shown only where it can be hovered and moved. Elsewhere
	   — below the split, under reduced motion, or on a coarse pointer — the fitted
	   chart is drawn in the page instead, so every dot stays reachable with no drag. */
	/* The Overview reads the chart backdrop's state from context rather than re-deriving the
	   same conditions, so the chart backdrop and its in-page stand-in can never both render or
	   both vanish, and the chart is always sized by the one scale the shell holds. */
	const chartBackdrop = createBullseyeChartBackdrop(
		() => isOverview,
		() => !isMobile.current && panCapability.allowed
	);
	const chartBackdropShown = $derived(chartBackdrop.shown);
	/* The Overview's focus state: at rest the dashboard reads, focused the bullseye
	   answers. Created beside the bullseye view state and shared the same way, so
	   the edge control, the dashboard and the chart backdrop agree. */
	const focus = createOverviewFocus({ isOverview: () => isOverview });
	setOverviewFocus(focus);
	const isSettingsPage = $derived(page.url.pathname === '/settings');
	const isConfigurationPage = $derived(page.url.pathname === '/configuration');
	/* These two pages scroll under the title, so the viewport fades its top edge. Only they
	   pay for the observers; the Workers table's churning rows never would. */
	const scrollsUnderTitle = $derived(isConfigurationPage || isSettingsPage);
	const fadeTopEdge: Attachment<HTMLElement> = (node) => {
		if (!scrollsUnderTitle) return;
		const fade = scrollFade(node);
		return () => fade.destroy();
	};

	/* The document's own title, derived from what the route and the Worksite say
	   rather than written into the DOM by hand: "View — Worksite — Wobble", or
	   "View — Wobble" while there is no Worksite to name. */
	const documentTitle = $derived(
		[routeTitle(page.data.titleKey), page.data.worksite?.name ?? '', m.app_name()]
			.filter(Boolean)
			.join(' — ')
	);

	/* A dirty draft cancels the navigation and re-issues it once the reader has
	   answered. Cancelling rather than merely warning is what makes Stay a real
	   Stay: the destination is held as the intent's own callback, so nothing has
	   to remember it, and the resumed navigation is the guard's release — which is
	   why it cannot raise a second prompt. */
	beforeNavigate((navigation) => {
		/* For a link to the address already open, SvelteKit reruns every load, and the root
		   load answers with the data the owner already has. Ask the owner to read again
		   instead. Nothing is left, so a draft stays. */
		if (navigation.type === 'link' && navigation.to?.url.href === location.href) {
			navigation.cancel();
			void activeWorksite
				.refresh()
				.catch((error) => console.error('Could not read the Worksite again.', error));
			return;
		}
		if (unsaved.released) return;
		if (!configurationDraft.hasUnsavedChanges) return;

		const to = navigation.to;
		if (!to) return;
		// A query or hash change is not leaving the draft behind.
		if (to.url.pathname === page.url.pathname) return;

		navigation.cancel();

		const destination = destinationLabel(to.url.pathname);
		void unsaved.request({
			title: m.unsaved_title(),
			description: m.unsaved_leave_configuration({ destination }),
			confirmLabel: m.unsaved_discard_and_leave(),
			// The destination is the URL the cancelled navigation already resolved,
			// so there is no route to hand `resolve` here.
			// eslint-disable-next-line svelte/no-navigation-without-resolve -- resolve() takes a route path, not the full URL this resumes.
			run: () => goto(to.url.href)
		});
	});

	/* The platform's own unload warning, registered only while there is something
	   to lose. The copy is the browser's, not ours: a page cannot word it. */
	$effect(() => {
		if (!configurationDraft.hasUnsavedChanges) return;

		const warn = (event: BeforeUnloadEvent) => event.preventDefault();
		window.addEventListener('beforeunload', warn);
		return () => window.removeEventListener('beforeunload', warn);
	});

	/* WKWebView ignores beforeunload on window close, so under Tauri the close request
	   itself is held and put to the same prompt. Cmd+Q on macOS quits the app without
	   a close request, so it still bypasses this. */
	$effect(() => {
		if (!configurationDraft.hasUnsavedChanges) return;

		return onWindowCloseRequested((keepOpen) => {
			keepOpen();
			void unsaved.request({
				title: m.unsaved_title(),
				description: m.unsaved_close(),
				confirmLabel: m.unsaved_discard_and_close(),
				run: () => destroyWindow()
			});
		});
	});

	/* Cmd+Q, the app menu's Quit and the Dock all arrive as one quit request. Clean, it
	   quits once any draft write on the way has landed; dirty, it asks first. Stay leaves
	   the app running. */
	$effect(() =>
		onQuitRequested(() => {
			void unsaved.request({
				title: m.unsaved_title(),
				description: m.unsaved_quit(),
				confirmLabel: m.unsaved_discard_and_quit(),
				run: async () => {
					await settleDraftWrites();
					await exitApp();
				}
			});
		})
	);

	const onShortcut = createShortcutHandler({
		hasWorksite: () => !!data.worksite,
		pathname: () => page.url.pathname,
		isConfigurationPage: () => isConfigurationPage,
		requestNewWorker: () => editModel.requestNewWorker()
	});

	$effect(() => {
		const activeWorksiteId = data.worksite?.id ?? null;
		const generationBefore = overviewEntranceAnimation.generation;
		overviewEntranceAnimation.observe(activeWorksiteId);
		if (overviewEntranceAnimation.generation !== generationBefore && activeWorksiteId === null) {
			overviewEntranceAnimation.settle();
		}
	});

	$effect(() => {
		if (!isOverview && overviewEntranceAnimation.state === 'running')
			overviewEntranceAnimation.settle();
		if (
			isOverview &&
			panCapability.reducedMotion &&
			overviewEntranceAnimation.state === 'running'
		) {
			overviewEntranceAnimation.settle();
		}
	});

	/* Focus returns to rest on every Overview entrance animation, as the zoom does; and when
	   the chart backdrop goes away mid-focus, so the dashboard never sits slid and inert
	   where the fitted chart is drawn instead. The generation read subscribes the
	   reset to entrance animations claimed on this route too: switching Worksites claims a
	   new generation without a navigation. */
	$effect(() => {
		void overviewEntranceAnimation.generation;
		focus.resetOnEntranceAnimation();
	});
	$effect(() => {
		if (!chartBackdrop.shown) focus.blur();
	});

	/* Created after the Overview's entrance animation effects, as the settings effects were on
	   main, so effects still run in their original order. */
	const settingsSync = createSettingsSync(untrack(() => data.settings));
	const settingsContext = settingsSync.context;
	setContext(appSettingsContextKey, settingsContext);
	/* The scheduled backup: the keeper prompts the core to copy when one is due, and a failed
	   copy shows in the banner below until a later copy works. */
	const autoBackup = createAutoBackup();
	setContext(autoBackupContextKey, autoBackup);

	onMount(() => {
		// One native handoff per document initialization. A preference save never runs
		// this; a post-Restore reload does, with the new resolved locale.
		void initializeNativeLocale(appliedLocale(), {
			edit: m.native_menu_edit(),
			window: m.native_menu_window(),
			quit: m.native_menu_quit()
		}).catch((error) => console.error('Could not initialize the native menu language.', error));
		const stopSettingsSync = settingsSync.start();
		const stopAutoBackup = autoBackup.start();
		return () => {
			stopSettingsSync();
			stopAutoBackup();
		};
	});
	// The pad fills the scrollport. Enter from just above the resting position
	// so the translation never adds a scrollbar to an otherwise fitted page.
	function pageMotion(node: HTMLElement) {
		let previousPath = untrack(() => page.url.pathname);
		let previousWorksite = untrack(() => data.worksite?.id);
		$effect(() => {
			const path = page.url.pathname;
			const worksite = data.worksite?.id;
			const switched = previousWorksite !== worksite;
			const navigated = previousPath !== path;
			previousPath = path;
			previousWorksite = worksite;
			if ((!switched && !navigated) || reducedMotion()) return;
			// Overview has its own entrance for a new Worksite.
			if (path === '/overview' && overviewEntranceAnimation.state === 'running') return;
			const animation = node.animate(
				[
					{ opacity: switched ? 0.4 : 0.68, translate: switched ? '0 0' : '0 -4px' },
					{ opacity: 1, translate: '0 0' }
				],
				{ duration: MOTION_MS.base, easing: 'ease-out' }
			);
			return () => animation.cancel();
		});
	}
</script>

<svelte:window oncontextmenu={suppressContextMenu} onkeydown={onShortcut} />
<svelte:head>
	<title>{documentTitle}</title>
</svelte:head>
<!-- --sidebar-width is the reserved column, not the rail card. The card is inset
     within it by the rail's own outer margin, which it carries as padding
     (navigation-rail.svelte), so 15rem here is 13.25rem of card plus 0.875rem all
     round. Changing either number means changing the other. -->
<!-- One tooltip clock for the app: a hover must rest before a tip opens, and a second tip
     opens at once while the reader is still sweeping across controls. -->
<Tooltip.Provider delayDuration={500} skipDelayDuration={300}>
	<Sidebar.Provider class="h-dvh min-h-0 w-full overflow-clip" style="--sidebar-width: 15rem;">
		<a
			href="#main-content"
			class="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded-control focus:bg-panel focus:px-3 focus:py-2 focus:text-sm focus:font-medium focus:ring-1 focus:ring-rule-strong focus:outline-none"
		>
			{m.shell_skip_to_content()}
		</a>
		<NavigationRail worksite={data.worksite} worksites={data.worksites} />
		<!-- The vendored Inset paints `bg-background` because the provider fills the
	     gap behind it for the `inset` variant. The rail is `variant="floating"`,
	     whose gutter is the page's own wash, so the Inset overrides that fill and
	     the wash runs unbroken from the gutter into the content. -->
		<Sidebar.Inset
			id="main-content"
			tabindex={-1}
			aria-label={m.shell_main_content()}
			class={cn(
				'relative isolate flex min-h-0 min-w-0 flex-1 flex-col bg-transparent focus:outline-none',
				/* The Overview dashboard and the bullseye floor both run under the
				   navigation rail, in the chart backdrop and the fitted form alike. */
				isOverview || chartBackdropShown
					? '[clip-path:inset(0_0_0_calc(-1*var(--overview-rail-reach)))]'
					: 'overflow-clip'
			)}
			data-bullseye-base-surface={chartBackdropShown && data.worksite ? '' : undefined}
		>
			<!-- The header paints nothing of its own — no fill, no blur, no edge — so
		     the bullseye chart backdrop reads continuously behind it. It sits above the
		     focused chart backdrop, so the zoomed chart slides under the breadcrumbs and
		     actions instead of covering them. -->
			<AppHeaderBar
				importInPage={isOverview && data.workers.length === 0}
				worksite={data.worksite}
				class="relative z-[4]"
			/>
			{#if sync.notice}
				<div
					role="alert"
					class="relative z-[4] flex items-center justify-between gap-3 border-y border-rule bg-inset px-6 py-2 text-sm font-medium text-state-error"
				>
					{sync.notice}
					<a class="shrink-0 underline" href={resolve('/configuration#sync')}>{m.sync_title()}</a>
				</div>
			{/if}
			{#if settingsContext.saveError}
				<p role="alert" class="bg-inset px-4 py-2 text-sm text-state-error lg:px-6">
					{settingsContext.saveError}
				</p>
			{:else if settingsContext.syncError}
				<p role="status" class="bg-inset px-4 py-2 text-sm text-ink-2 lg:px-6">
					{m.shell_settings_stale()}
				</p>
			{/if}
			{#if autoBackup.status?.failure && !isSettingsPage}
				<p role="alert" class="bg-inset px-4 py-2 text-sm text-state-error lg:px-6">
					{m.shell_auto_backup_failed()}
				</p>
			{/if}

			<!-- The lead above the page title is chrome a no-scroll surface buys
		     height back from; layout.css tightens it through --page-header-lead. -->
			<!-- Above the focused chart backdrop with the header, so the title row does too. -->
			<div class="relative z-[4] shrink-0 px-4 pt-(--page-header-lead,0.5rem) lg:px-6">
				<!-- The chart help stands beside the Overview title rather than in the
			     column's foot, where it spent height the Breakdown needs. Only that
			     route hands PageHeader an accessory. -->
				<PageHeader>
					{#snippet titleAccessory()}
						{#if isOverview && data.worksite}
							<ChartHelp committeeGoal={data.worksite.committeeGoal} />
						{/if}
					{/snippet}
					{#snippet titleTrailing()}
						{#if isOverview && chartBackdropShown && data.worksite && data.workers.length}
							<OverviewMode />
						{/if}
					{/snippet}
				</PageHeader>
			</div>

			<div
				data-testid="tab-scroll-viewport"
				data-scroll-viewport
				{@attach fadeTopEdge}
				class={cn(
					'z-0 min-h-0 min-w-0 flex-1 overflow-auto',
					/* These pages scroll under the title; a fade gives the viewport a clean top edge. */
					scrollsUnderTitle && 'scroll-fade',
					noScrollSurface && 'no-scroll-enforced surface-no-scroll'
				)}
			>
				<div
					{@attach pageMotion}
					class={cn(
						'flex min-h-full flex-col px-4 pt-3 pb-4 lg:px-6 lg:pt-4 lg:pb-6',
						edgeToEdge && 'h-full min-h-0',
						noScrollSurface && 'no-scroll-fill',
						isMapping && 'mapping-fill',
						/* The map's canvas is the whole point of the surface: below the
					   Shell tier the page gives up its own side and bottom gutter so
					   the drawing area uses the available width while keeping title rhythm. */
						(isMapping || isOverview) && 'max-lg:px-2 max-lg:pb-2'
					)}
				>
					<Card.Root
						class={cn(
							'h-full min-h-0 min-w-0 flex-1',
							(edgeToEdge || scrollsUnderTitle) && '[--card-spacing:0px]',
							/* The card's own inset doubles the page gutter; on the map it
						   goes below the Shell tier for the same reason. */
							(isMapping || isOverview) && 'max-lg:[--card-spacing:0px]',
							/* The Overview bullseye is a chart backdrop behind the pad, so the pad
						   gives up its surface; the panels carry their own. Mapping and the
						   Workers table do the same: each panel is its own surface on the page, so a
						   gap of page ground and its shadow separate it from the glass rail
						   beside it. */
							(isOverview || isMapping || edgeToEdge || isConfigurationPage || isSettingsPage) &&
								'bg-transparent',
							/* The dashboard carries its own panels over the bullseye floor, so the
							   card paints no surface of its own: no fill, no edge, no shadow. */
							isOverview && 'border-transparent shadow-none',
							/* Configuration's save bar is the one thing in the app that sticks to
						   the foot of the pad. The card's overflow-hidden is what normally clips
						   its corners, but it is also a nearer scrollport than the page scroller,
						   which leaves `sticky bottom-0` with nothing to stick to — so on this
						   route the clip is given up in exchange for the bar actually holding.
						   Mapping and Workers give it up too, so a panel's own shadow is not
						   clipped at the pad's edge. The dashboard runs to the rail, so its
						   clip is given up as well. */
							(isConfigurationPage || isSettingsPage || isMapping || edgeToEdge || isOverview) &&
								'overflow-visible'
						)}
					>
						<Card.Content
							class={cn(
								'flex min-h-0 min-w-0 flex-1 flex-col',
								/* Configuration and Settings run their sections to the title's own
							   leading edge instead of insetting a second time. */
								(edgeToEdge || scrollsUnderTitle) && 'px-0',
								/* Desktop keeps the card's own inset; below the Shell tier
							   the map runs full-bleed like the Workers table does. */
								(isMapping || isOverview) && 'max-lg:px-0'
							)}
						>
							{#if data.worksite || isSettingsPage}
								{@render children()}
							{:else}
								<!-- Almost the only control on the Overview empty shell, so it has
							     to re-enable the pointer the bullseye chart backdrop's pass-through
							     takes away; the page's own controls do the same where they
							     sit. Without this the button is unhittable on /overview. -->
								<section
									class="pointer-events-auto m-auto flex max-w-md flex-col items-center justify-center gap-4 rounded-surface bg-panel p-8 text-center shadow-surface"
								>
									<h2 class="text-2xl font-semibold tracking-headline">
										{m.onboarding_create_title()}
									</h2>
									<p class="max-w-md text-sm text-muted-foreground">
										{m.empty_create_worksite_body()}
									</p>
									<Button
										class="mt-1 min-h-tap min-w-44"
										onclick={() =>
											void (firstWorksite.created
												? firstWorksite.continueSetup()
												: firstWorksite.create())}
										disabled={firstWorksite.creating || firstWorksite.navigating}
									>
										{firstWorksite.creating
											? m.onboarding_creating()
											: firstWorksite.created
												? m.onboarding_continue_setup()
												: m.empty_new_worksite()}
									</Button>
									{#if firstWorksite.error}
										<p role="alert" class="text-sm text-state-error">{firstWorksite.error}</p>
									{/if}
								</section>
							{/if}
						</Card.Content>
					</Card.Root>
				</div>
			</div>
			<!-- The chart backdrop is mounted after the page so the Overview's own heading and
		     controls come first in tab order; its absolute, negative stacking keeps it
		     behind them with no visual change. -->
			{#if chartBackdropShown && data.worksite}
				<BullseyeBase
					workers={data.workers}
					attributes={data.attributes}
					zoom={chartBackdrop.zoom}
					entranceAnimationState={isOverview ? overviewEntranceAnimation.state : 'idle'}
					entranceAnimationElapsed={overviewEntranceAnimation.elapsed}
				/>
				<CommitteeColumn
					workers={data.workers}
					attributes={data.attributes}
					target={data.worksite?.committeeGoal ?? 5}
				/>
				<OverviewResetZoom />
			{/if}
		</Sidebar.Inset>
	</Sidebar.Provider>
</Tooltip.Provider>

<UnsavedChangesDialog guard={unsaved} />
{#if joinHost.current}
	{@const session = joinHost.current}
	{#key session.id}
		<JoinWorksiteDialog
			open={true}
			replace={session.mode === 'replace'}
			sessionId={session.id}
			onOpenChange={(next) => {
				if (!next) joinHost.close(session.id);
			}}
		/>
	{/key}
{/if}
