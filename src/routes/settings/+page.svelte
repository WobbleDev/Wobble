<script lang="ts">
	import SaveStatus from '#lib/shared/ui/save-status.svelte';
	/*
	 * Settings. The page owns the section index and its scroll-follow, the section search,
	 * the save state and the installation's runtime reading; each section is a well under
	 * #lib/features/settings/wells. Order: working data and recovery, appearance, the
	 * installation, then the collapsed Not available yet group and Reset last. Theme,
	 * Density, the Accessibility controls, the Date and Time formats, Language and Reset
	 * are live through the app-settings context, and Export backup writes a copy of the
	 * database through the desktop shell.
	 */
	import { getContext, onMount, untrack } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { dataErrorCopy, type DataErrorCopy } from '#lib/client/data-api.ts';
	import { core } from '#lib/client/generated/core.ts';
	import type { RuntimeReply } from '#lib/client/generated/RuntimeReply.ts';
	import { appSettingsContextKey, type AppSettingsContext } from '#lib/shared/app/app-settings.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { panelSurface } from '#lib/shared/ui/panel-styles.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { RuntimeReading } from '#lib/features/settings/runtime-details.ts';
	import { matchSections, matchesSyncSignpost } from '#lib/features/settings/settings-search.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { scrollToSection } from '#lib/shared/sync/scroll-to-section.ts';
	import AboutWell from '#lib/features/settings/wells/about-well.svelte';
	import AccessibilityWell from '#lib/features/settings/wells/accessibility-well.svelte';
	import BackupsWell from '#lib/features/settings/wells/backups-well.svelte';
	import DataWell from '#lib/features/settings/wells/data-well.svelte';
	import DensityWell from '#lib/features/settings/wells/density-well.svelte';
	import DiagnosticsWell from '#lib/features/settings/wells/diagnostics-well.svelte';
	import GeneralWell from '#lib/features/settings/wells/general-well.svelte';
	import PrivacyWell from '#lib/features/settings/wells/privacy-well.svelte';
	import SecurityWell from '#lib/features/settings/wells/security-well.svelte';
	import RegionWell from '#lib/features/settings/wells/region-well.svelte';
	import ResetWell from '#lib/features/settings/wells/reset-well.svelte';
	import ShortcutsWell from '#lib/features/settings/wells/shortcuts-well.svelte';
	import ThemeWell from '#lib/features/settings/wells/theme-well.svelte';
	import UpdatesWell from '#lib/features/settings/wells/updates-well.svelte';

	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	/* ── Navigation ─────────────────────────────────────────────────────────── */

	const sections = $derived([
		{ id: 'data', label: m.settings_data_title() },
		{ id: 'backups', label: m.settings_backups_title() },
		{ id: 'privacy', label: m.settings_privacy_title() },
		{ id: 'security', label: m.settings_security_title() },
		{ id: 'theme', label: m.settings_theme_title() },
		{ id: 'density', label: m.settings_density_title() },
		{ id: 'accessibility', label: m.settings_accessibility_title() },
		{ id: 'region', label: m.settings_region_title() },
		{ id: 'general', label: m.settings_general_title() },
		{ id: 'diagnostics', label: m.settings_diagnostics_title() },
		{ id: 'shortcuts', label: m.settings_shortcuts_title() },
		{ id: 'about', label: m.settings_about_nav() },
		{ id: 'updates', label: m.settings_updates_title() },
		{ id: 'reset', label: m.settings_reset_title() }
	] as const);

	/* ── Search ─────────────────────────────────────────────────────────────── */

	let query = $state('');
	/* The wells' own text, read when the query changes: the wells are the one source of
	   what each section says, so the search cannot drift from the page. */
	let wellText = $state<Record<string, string>>({});
	let cachedWells = false;
	let rowTextCache = new WeakMap<HTMLElement, string>();

	function readWellText() {
		if (cachedWells) return;
		cachedWells = true;
		rowTextCache = new WeakMap();
		wellText = Object.fromEntries(
			Array.from(document.querySelectorAll<HTMLElement>('[data-well]')).map((well) => [
				well.id,
				well.textContent ?? ''
			])
		);
	}

	const matches = $derived(
		matchSections(
			query,
			sections.map((section) => ({ ...section, text: wellText[section.id] ?? '' }))
		)
	);
	const searching = $derived(query.trim() !== '');

	function jumpTo(id: string) {
		selectSection(id);
		scrollWellToTop(id);
	}

	/* Scrolls the page's own scroller and nothing above it. scrollIntoView also scrolls every
	   ancestor that can scroll, and the shell's main column is overflow-hidden: that still
	   counts, so the jump slid the header, the title and the rail's frame up out of view and
	   left them there, on Configuration too, until the app was reloaded. */
	function scrollWellToTop(id: string) {
		scrollToSection(id, { reducedMotion: reducedMotion() });
	}

	const showSyncSignpost = $derived(searching && matchesSyncSignpost(query));

	function onSearchKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter' && matches[0]) {
			event.preventDefault();
			jumpTo(matches[0].id);
		} else if (event.key === 'Escape' && query) {
			event.preventDefault();
			query = '';
		}
	}

	let activeSection = $state<string>('data');
	let indexNode = $state<HTMLElement>();

	// Reveal the current section horizontally without scrolling the outer shell.
	$effect(() => {
		const current = activeSection;
		void matches;
		const index = indexNode;
		const item = index?.querySelector<HTMLElement>(`a[href="#${current}"]`);
		if (!index || !item || index.scrollWidth <= index.clientWidth) return;
		const edge = index.getBoundingClientRect();
		const link = item.getBoundingClientRect();
		const dx = Math.min(link.left - edge.left, 0) || Math.max(link.right - edge.right, 0);
		if (dx) index.scrollBy({ left: dx, behavior: reducedMotion() ? 'auto' : 'smooth' });
	});

	// Preserve live editors, focus and any open recovery flows while searching.
	// Diff the active match set so already-matching wells do not restart their CSS animation.
	let prevMatched = new SvelteSet<HTMLElement>();
	$effect(() => {
		const nextMatched = new SvelteSet<HTMLElement>();
		if (searching) {
			for (const section of matches) {
				const well = document.getElementById(section.id);
				if (!well) continue;
				nextMatched.add(well);
				const rows = Array.from(well.querySelectorAll<HTMLElement>('[data-row]'));
				for (const row of rows) {
					let text = rowTextCache.get(row);
					if (text === undefined) {
						text = row.textContent ?? '';
						rowTextCache.set(row, text);
					}
					if (matchSections(query, [{ id: row.id, label: section.label, text }]).length) {
						nextMatched.add(row);
					}
				}
			}
		}
		untrack(() => {
			for (const el of prevMatched) {
				if (!nextMatched.has(el)) delete el.dataset.settingsMatch;
			}
			for (const el of nextMatched) {
				if (!prevMatched.has(el)) el.dataset.settingsMatch = '';
			}
			prevMatched = nextMatched;
		});
	});
	/* A click is a choice the scroll position cannot always express: the last cards are
	   shorter than the scroll left under them, so they cannot bring their own top to the
	   reading line. The click holds until the reader scrolls. */
	let pinnedSection: string | null = null;

	/* The page scrolls inside the shell, not the window, so the index measures against that
	   scroller and listens for scroll in the capture phase. The wells do not change on this
	   page, so the list is read once, and one measurement per frame is enough: scroll events
	   can arrive faster than the reader can see the index move. */
	const readingLine = 160;

	function selectSection(id: string) {
		pinnedSection = id;
		activeSection = id;
	}

	onMount(() => {
		const viewport = document.querySelector<HTMLElement>('[data-scroll-viewport]');
		const wells = Array.from(document.querySelectorAll<HTMLElement>('[data-well]'));

		/* The index follows the reader: the last well whose top has passed the reading line is
		   current. The last cards are shorter than the scroll left under them, so their tops
		   never reach the fixed line; over that final stretch the line slides down with them,
		   so each one still gets its turn. */
		function followReader() {
			if (pinnedSection || !viewport) return;

			const last = wells[wells.length - 1];
			if (!last) return;

			const max = viewport.scrollHeight - viewport.clientHeight;
			const remaining = max - viewport.scrollTop;
			/* How far the last well's top lands below the line at the foot of the page. */
			const slack = last.getBoundingClientRect().top - remaining - readingLine;

			const line =
				max > 0 && slack > 0
					? readingLine + Math.min(Math.max(slack - remaining, 0), slack)
					: readingLine;

			let current = wells[0]?.id ?? 'data';
			for (const well of wells) {
				if (well.getBoundingClientRect().top <= line + 1) current = well.id;
			}
			activeSection = current;
		}

		let frame = 0;
		function scheduleFollowReader() {
			if (frame !== 0) return;
			frame = requestAnimationFrame(() => {
				frame = 0;
				followReader();
			});
		}

		followReader();
		void loadRuntime();
		if (window.location.hash) {
			const id = decodeURIComponent(window.location.hash.slice(1));
			if (sections.some((section) => section.id === id)) selectSection(id);
			requestAnimationFrame(() =>
				scrollToSection(id, {
					reducedMotion: reducedMotion()
				})
			);
		}
		viewport?.addEventListener('scroll', scheduleFollowReader, { passive: true });

		/* Density changes the scroller's own height and the wells' heights change as their
		   contents resolve, so the index has to re-measure when the scroller or the page
		   inside it changes size. */
		const resize = new ResizeObserver(scheduleFollowReader);
		if (viewport) {
			resize.observe(viewport);
			for (const child of viewport.children) resize.observe(child);
		}

		/* Any input that can move the page takes the index back from a link click. The
		   link's own pointerdown releases the old pin before the click sets the new one. */
		const releasePin = () => (pinnedSection = null);
		const releaseOn = ['wheel', 'touchstart', 'keydown', 'pointerdown'] as const;
		for (const type of releaseOn) {
			window.addEventListener(type, releasePin, { capture: true, passive: true });
		}

		return () => {
			cancelAnimationFrame(frame);
			window.removeEventListener('scroll', scheduleFollowReader, { capture: true });
			for (const type of releaseOn) {
				window.removeEventListener(type, releasePin, { capture: true });
			}
			resize.disconnect();
		};
	});

	/* The running installation's identity, shared by Diagnostics and About. A failed read
	   keeps its error, so the wells can say the read failed instead of pretending each value
	   is simply unavailable. */
	let runtimeValue = $state<RuntimeReply | null>(null);
	let runtimeLoading = $state(true);
	let runtimeError = $state<DataErrorCopy | null>(null);
	const runtime = $derived<RuntimeReading>({
		value: runtimeValue,
		loading: runtimeLoading,
		error: runtimeError
	});

	async function loadRuntime(): Promise<void> {
		runtimeLoading = true;
		runtimeError = null;
		try {
			runtimeValue = await core.readRuntime(null);
		} catch (error) {
			runtimeError = dataErrorCopy(error, m.settings_data_error_read_details());
		} finally {
			runtimeLoading = false;
		}
	}
</script>

<div
	class="settings-page grid w-full min-w-0 items-start gap-3 lg:grid-cols-[11rem_minmax(0,1fr)] lg:gap-8"
>
	<!-- One index at both widths. Compact windows scroll its strip independently. -->
	<nav
		bind:this={indexNode}
		data-searching={searching}
		aria-label={m.settings_sections_nav()}
		class="sticky top-0 z-10 min-w-0 overflow-x-auto overscroll-contain bg-page py-1 lg:top-6 lg:max-h-[calc(100dvh-10rem)] lg:overflow-y-auto lg:bg-transparent"
	>
		<ul
			aria-label={searching ? m.settings_search_results() : undefined}
			class="flex gap-0.5 p-0.5 lg:grid"
		>
			{#each matches as section (section.id)}
				<li class="shrink-0">
					<a
						href="#{section.id}"
						aria-current={activeSection === section.id ? 'location' : undefined}
						onclick={(event) => {
							event.preventDefault();
							jumpTo(section.id);
						}}
						class="flex min-h-tap items-center rounded-control px-3 py-1.5 text-sm whitespace-nowrap text-ink-3 transition-colors duration-(--motion-fast) hover:bg-hover hover:text-ink focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-focus focus-visible:outline-solid aria-[current=location]:bg-panel aria-[current=location]:font-medium aria-[current=location]:text-ink aria-[current=location]:shadow-surface lg:block lg:min-h-0 lg:whitespace-normal"
					>
						{section.label}
					</a>
				</li>
			{/each}
		</ul>
	</nav>

	<div class="@container grid min-w-0 gap-4" aria-busy={settings.saving}>
		<div class="grid gap-2">
			<div class="flex flex-wrap items-center justify-between gap-1">
				<p class="text-sm text-ink-3">{m.settings_scope_note()}</p>
				{#if settings.saving}
					<p class="text-sm" aria-live="polite" data-save-status>
						<SaveStatus state="saving">{m.settings_saving()}</SaveStatus>
					</p>
				{/if}
				<p class="text-xs font-medium text-ink-2 tabular-nums" role="status" aria-live="polite">
					{#if searching}
						{matches.length === 0
							? m.settings_search_none()
							: matches.length === 1
								? m.settings_search_match_one()
								: m.settings_search_match_many({ count: matches.length })}
					{/if}
				</p>
			</div>
			<Input
				type="search"
				bind:value={query}
				oninput={() => {
					if (!cachedWells) readWellText();
				}}
				onfocus={() => {
					cachedWells = false;
					readWellText();
				}}
				onkeydown={onSearchKeydown}
				aria-label={m.settings_search_label()}
				placeholder={m.settings_search_label()}
				data-settings-search
			/>
		</div>

		{#if showSyncSignpost}
			<section
				class="{panelSurface} grid gap-2 p-5"
				aria-labelledby="settings-sync-signpost-title"
				data-testid="settings-sync-signpost"
			>
				<h2 id="settings-sync-signpost-title" class="section-title">
					{m.settings_sync_signpost_title()}
				</h2>
				<p class="text-sm text-ink-3">{m.settings_sync_signpost_body()}</p>
				<div>
					<Button href={resolve('/configuration#sync')} tapTarget="regular">
						{m.settings_sync_signpost_action()}
					</Button>
				</div>
			</section>
		{/if}

		<!-- ── Data and recovery ── -->
		<DataWell />
		<BackupsWell />
		<PrivacyWell encrypted={page.data.boot.state === 'open' && page.data.boot.encrypted} />
		<SecurityWell />

		<!-- ── Appearance and accessibility ── -->
		<ThemeWell />
		<DensityWell />
		<AccessibilityWell />
		<RegionWell />

		<!-- ── This installation ── -->
		<GeneralWell />
		<DiagnosticsWell {runtime} />
		<ShortcutsWell />
		<AboutWell {runtime} />
		<UpdatesWell {runtime} />

		<!-- ── Reset ── -->
		<ResetWell />
	</div>
</div>

<style>
	nav {
		scrollbar-width: thin;
	}
	nav[data-searching='true'] li {
		animation: index-in var(--motion-fast) var(--ease-out);
	}
	@keyframes index-in {
		from {
			opacity: 0.45;
			translate: 0 2px;
		}
	}
	.settings-page :global([data-well][data-settings-match] > header),
	.settings-page :global([data-row][data-settings-match]) {
		box-shadow: inset 3px 0 var(--ink);
		background: color-mix(in oklab, var(--ink) 4%, transparent);
	}
	@media (forced-colors: active) {
		.settings-page :global([data-well][data-settings-match] > header),
		.settings-page :global([data-row][data-settings-match]) {
			border-inline-start: 3px solid Highlight;
		}
	}
	.settings-page :global([data-well][data-settings-match]) {
		animation: index-in var(--motion-fast) var(--ease-out);
	}
</style>
