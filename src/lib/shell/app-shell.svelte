<script lang="ts">
	import { onMount, setContext, untrack } from 'svelte';
	import { appSettingsContextKey } from '#lib/shared/app/app-settings.ts';
	import * as Sidebar from '#lib/components/ui/sidebar/index.ts';
	import { createSettingsSync } from '#lib/shell/settings-sync.svelte.ts';
	import {
		autoBackupContextKey,
		createAutoBackup
	} from '#lib/features/settings/auto-backup.svelte.ts';
	import { createUpdates, updatesContextKey } from '#lib/features/settings/updates.svelte.ts';
	import {
		checkForUpdate,
		installUpdate,
		onUpdateProgress,
		updatesSupported
	} from '#lib/client/updates.ts';
	import { settleDraftWrites } from '#lib/client/worker-drafts-api.ts';
	import { createShortcutHandler, hasCommandModifier } from '#lib/shell/shortcuts.svelte.ts';
	import { appLockContextKey, createAppLock } from '#lib/shared/app/app-lock.svelte.ts';
	import { createIdleLock } from '#lib/shared/app/idle-lock.svelte.ts';
	import IdleLockWarning from '#lib/shell/idle-lock-warning.svelte';
	import LockScreen from '#lib/shell/lock-screen.svelte';
	import { core } from '#lib/client/generated/core.ts';
	import { storeTyping } from '#lib/client/worker-drafts-api.ts';
	import type { BootStatus } from '#lib/client/generated/BootStatus.ts';
	import {
		isTouchIdAvailable,
		onLockRequested,
		onSystemLocked,
		unlockWithTouchId
	} from '#lib/client/tauri-window.ts';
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
	import {
		createOverviewEntranceAnimationController,
		setOverviewEntranceAnimationController
	} from '#lib/features/overview/overview-entrance-animation.svelte.ts';
	import { IsFittedDesktop } from '#lib/hooks/is-mobile.svelte.ts';
	import { PanCapability } from '#lib/hooks/pan-capability.svelte.ts';
	import { afterNavigate } from '$app/navigation';
	import { page } from '$app/state';
	import { cn } from '#lib/utils.ts';
	import * as Tooltip from '#lib/components/ui/tooltip/index.ts';
	import type { Attachment } from 'svelte/attachments';
	import { scrollFade } from '#lib/shared/app/scroll-fade.ts';
	import PageFrame from '#lib/shell/page-frame.svelte';
	import { layoutFor, scrollsUnderTitle } from '#lib/shell/page-frame.ts';
	import PageHeader from '#lib/shell/page-header.svelte';
	import { suppressContextMenu } from '#lib/shell/context-menu.ts';
	import { createOverviewEffects } from '#lib/shell/overview-effects.svelte.ts';
	import { createPageMotion } from '#lib/shell/page-motion.svelte.ts';
	import NoWorksite, { createShellFirstWorksite } from '#lib/shell/no-worksite.svelte';
	import ShellBanners from '#lib/shell/shell-banners.svelte';
	import ShellJoinDialog from '#lib/shell/shell-join-dialog.svelte';
	import { createShellSync } from '#lib/shell/shell-sync.svelte.ts';
	import { guardUnsavedChanges } from '#lib/shell/unsaved-guards.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { initializeNativeLocale } from '#lib/client/native-shell.ts';
	import { appliedLocale } from '#lib/i18n/locale.ts';
	import { routeTitle } from '#lib/i18n/route-copy.ts';
	import { setEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import type { Snippet } from 'svelte';
	import { choiceAttributes } from '#lib/domain-vocabulary.ts';
	import type { WorksiteDataset } from '#lib/shared/app/worksite-dataset.ts';
	import { activeWorksite } from '#lib/shell/active-worksite.ts';
	import { setActiveWorksiteContext } from '#lib/shared/app/active-worksite.ts';
	let { children, data }: { children: Snippet; data: WorksiteDataset & { boot?: BootStatus } } =
		$props();
	setActiveWorksiteContext(activeWorksite);
	afterNavigate(() => void activeWorksite.afterNavigation());
	let touchIdAvailable = $state(false);
	const appLock = createAppLock({
		canLock: () => data.boot?.state === 'open' && Boolean(data.boot.encrypted),
		lockCore: async () => {
			// Typing not yet autosaved is stored first: the core refuses it once locked. Waited
			// for, because a draft write can still be queued, and calls are handled in no promised
			// order. The wait is short, and the cover is already up.
			await settleDraftWrites(1000);
			return core.lock(null);
		},
		unlockCore: (passphrase) => core.unlockApp({ passphrase }),
		touchIdEnabled: () => touchIdAvailable && settingsContext.touchIdUnlock,
		unlockTouchId: () => unlockWithTouchId(m.app_lock_touch_id_reason()),
		onUnlocked: () => {
			idleLock.onUnlocked();
			sync.flushAfterUnlock();
			// A draft save the lock refused (the Mac locked before it was sent) goes again.
			storeTyping();
		},
		clearSelection: () => window.getSelection()?.removeAllRanges()
	});
	setContext(appLockContextKey, appLock);
	const { sync, joinHost } = createShellSync(
		() => data.worksite?.id,
		() => appLock.locked
	);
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
	const firstWorksite = createShellFirstWorksite();
	const pageLayout = $derived(layoutFor(page.url.pathname, Boolean(data.worksite)));
	/* The one route whose bullseye is a chart backdrop behind the shell, rather than a
	   chart in the page beside the panels. */
	const isOverview = $derived(page.url.pathname === '/overview');
	const isFittedDesktop = new IsFittedDesktop();
	const panCapability = new PanCapability();
	/* The draggable chart backdrop is shown only where it can be hovered and moved. Elsewhere
	   — below the desktop fit floor, under reduced motion, or on a coarse pointer — the fitted
	   chart is drawn in the page instead, so every dot stays reachable with no drag. */
	/* The Overview reads the chart backdrop's state from context rather than re-deriving the
	   same conditions, so the chart backdrop and its in-page stand-in can never both render or
	   both vanish, and the chart is always sized by the one scale the shell holds. */
	const chartBackdrop = createBullseyeChartBackdrop(
		() => isOverview,
		() => isFittedDesktop.current && panCapability.allowed
	);
	const chartBackdropShown = $derived(chartBackdrop.shown);
	/* The Overview's focus state: at rest the dashboard reads, focused the bullseye
	   answers. Created beside the bullseye view state and shared the same way, so
	   the edge control, the dashboard and the chart backdrop agree. */
	const focus = createOverviewFocus({ isOverview: () => isOverview });
	setOverviewFocus(focus);
	const isSettingsPage = $derived(page.url.pathname === '/settings');
	const isConfigurationPage = $derived(page.url.pathname === '/configuration');
	/* Document pages scroll under the title, so the viewport fades its top edge. Fitted
	   and roster layouts skip the observers. */
	const shouldFadeTopEdge = $derived(scrollsUnderTitle(pageLayout));
	const fadeTopEdge: Attachment<HTMLElement> = (node) => {
		if (!shouldFadeTopEdge) return;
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

	guardUnsavedChanges(unsaved, () => configurationDraft.hasUnsavedChanges, {
		isLocked: () => appLock.locked,
		onQuitBlocked: (kind) => appLock.showQuitBlocked(kind)
	});

	const onShortcut = createShortcutHandler({
		hasWorksite: () => !!data.worksite,
		pathname: () => page.url.pathname,
		isConfigurationPage: () => isConfigurationPage,
		requestNewWorker: () => editModel.requestNewWorker(),
		isLocked: () => appLock.locked
	});

	createOverviewEffects({
		worksiteId: () => data.worksite?.id,
		isOverview: () => isOverview,
		overviewEntranceAnimation,
		panCapability,
		chartBackdrop,
		focus
	});

	/* Created after the Overview's entrance animation effects, as the settings effects were on
	   main, so effects still run in their original order. */
	const settingsSync = createSettingsSync(untrack(() => data.settings));
	const settingsContext = settingsSync.context;
	setContext(appSettingsContextKey, settingsContext);
	const idleLock = createIdleLock({
		enabled: () => appLock.canLock,
		isLocked: () => appLock.locked,
		limit: () => settingsContext.autoLockIdle,
		lock: () => {
			void appLock.lock();
		}
	});
	/* The scheduled backup: the keeper prompts the core to copy when one is due, and a failed
	   copy shows in the banner below until a later copy works. */
	const autoBackup = createAutoBackup();
	setContext(autoBackupContextKey, autoBackup);
	const updates = createUpdates({
		enabled: updatesSupported,
		isLocked: () => appLock.locked,
		check: checkForUpdate,
		install: installUpdate,
		onProgress: onUpdateProgress,
		confirmInstall: async (proceed) => {
			await unsaved.request({
				title: m.unsaved_title(),
				description: m.unsaved_update_restart(),
				confirmLabel: m.unsaved_discard_and_restart(),
				run: async () => {
					await settleDraftWrites();
					await proceed();
				}
			});
		}
	});
	setContext(updatesContextKey, updates);

	onMount(() => {
		void isTouchIdAvailable().then((available) => {
			touchIdAvailable = available;
		});
		// One native handoff per document initialization. A preference save never runs
		// this; a post-Restore reload does, with the new resolved locale.
		void initializeNativeLocale(appliedLocale(), {
			lock: m.native_menu_lock(),
			edit: m.native_menu_edit(),
			window: m.native_menu_window(),
			quit: m.native_menu_quit()
		}).catch((error) => console.error('Could not initialize the native menu language.', error));
		const isMac = typeof navigator !== 'undefined' && /Mac/i.test(navigator.platform);
		const onLockShortcut = (event: KeyboardEvent) => {
			if (appLock.locked) return;
			if (!hasCommandModifier(event, isMac)) return;
			if (event.key.toLowerCase() !== 'l') return;
			event.preventDefault();
			event.stopImmediatePropagation();
			void appLock.lock();
		};
		window.addEventListener('keydown', onLockShortcut, true);
		const stopLockMenu = onLockRequested(() => {
			void appLock.lock();
		});
		const stopSystemLocked = onSystemLocked(() => {
			appLock.lockFromCore();
		});
		const stopIdleLock = idleLock.start();
		const stopSettingsSync = settingsSync.start();
		const stopAutoBackup = autoBackup.start();
		void updates.checkOnLaunch();
		return () => {
			window.removeEventListener('keydown', onLockShortcut, true);
			stopLockMenu();
			stopSystemLocked();
			stopIdleLock();
			stopSettingsSync();
			stopAutoBackup();
			updates.dispose();
			appLock.dispose();
		};
	});
	const pageMotion = createPageMotion(
		() => data.worksite?.id,
		() => overviewEntranceAnimation.state === 'running'
	);
</script>

<svelte:window oncontextmenu={suppressContextMenu} onkeydown={onShortcut} />
<svelte:head>
	<title>{appLock.locked ? m.app_name() : documentTitle}</title>
</svelte:head>
<!-- --shell-rail-width (rail-card.css) is the reserved desktop column (15rem = 240px at
     Standard 100%). The floating card inside it takes asymmetric insets (--shell-rail-inset-start:
     1rem, --shell-rail-inset-end: 0.75rem) for a 212px card starting at x=16, paired with
     --shell-title-lead (0.25rem) on the header, title, and document/canvas frames (x=244). -->
<!-- One tooltip clock for the app: a hover must rest before a tip opens, and a second tip
     opens at once while the reader is still sweeping across controls. -->
<Tooltip.Provider delayDuration={500} skipDelayDuration={300}>
	<Sidebar.Provider
		class="h-dvh min-h-0 w-full overflow-clip"
		style="--sidebar-width: var(--shell-rail-width);"
		shortcutsDisabled={() => appLock.locked}
	>
		<a
			href="#main-content"
			class="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded-control focus:border focus:border-rule-strong focus:bg-panel focus:px-3 focus:py-2 focus:text-sm focus:font-medium focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus"
		>
			{m.shell_skip_to_content()}
		</a>
		<NavigationRail worksite={data.worksite} worksites={data.worksites} />
		<!-- The vendored Inset paints `bg-page` because the provider fills the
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
			<ShellBanners
				syncNotice={sync.notice}
				settings={settingsContext}
				backupFailed={!!autoBackup.status?.failure && !isSettingsPage}
			/>

			<!-- The lead above the page title is chrome a no-scroll surface buys
		     height back from; layout.css tightens it through --page-header-lead. -->
			<!-- Above the focused chart backdrop with the header, so the title row does too. -->
			<div
				class="relative z-[4] shrink-0 px-4 pt-(--page-header-lead,0.5rem) lg:pl-(--shell-title-lead)"
			>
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

			<PageFrame layout={pageLayout} viewportAttach={fadeTopEdge} motionAttach={pageMotion}>
				{#if data.worksite || isSettingsPage}
					{@render children()}
				{:else}
					<NoWorksite {firstWorksite} />
				{/if}
			</PageFrame>
			<!-- The chart backdrop is mounted after the page so the Overview's own heading and
		     controls come first in tab order; its absolute, negative stacking keeps it
		     behind them with no visual change. -->
			{#if chartBackdropShown && data.worksite}
				<BullseyeBase
					workers={data.workers}
					attributes={choiceAttributes(data.attributes)}
					zoom={chartBackdrop.zoom}
					entranceAnimationState={isOverview ? overviewEntranceAnimation.state : 'idle'}
					entranceAnimationElapsed={overviewEntranceAnimation.elapsed}
				/>
				<CommitteeColumn
					workers={data.workers}
					attributes={choiceAttributes(data.attributes)}
					target={data.worksite?.committeeGoal ?? 5}
				/>
				<OverviewResetZoom />
			{/if}
		</Sidebar.Inset>
	</Sidebar.Provider>
</Tooltip.Provider>

<UnsavedChangesDialog guard={unsaved} />
<ShellJoinDialog host={joinHost} />
<IdleLockWarning seconds={idleLock.warningSeconds} onStayUnlocked={() => idleLock.stayUnlocked()} />
<LockScreen {appLock} />
