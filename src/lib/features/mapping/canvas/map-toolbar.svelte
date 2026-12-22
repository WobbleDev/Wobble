<script lang="ts">
	/**
	 * The map's toolbar: the filter, grouping and zoom controls that change what
	 * the canvas draws.
	 */
	import GroupIcon from '@lucide/svelte/icons/group';
	import SearchIcon from '@lucide/svelte/icons/search';
	import ZoomInIcon from '@lucide/svelte/icons/zoom-in';
	import ZoomOutIcon from '@lucide/svelte/icons/zoom-out';
	import MaximizeIcon from '@lucide/svelte/icons/maximize';
	import CheckIcon from '@lucide/svelte/icons/check';
	import { onDestroy, tick } from 'svelte';
	import { parseZoomPercent } from '../zoom-input.ts';
	import HighlighterIcon from '@lucide/svelte/icons/highlighter';
	import ChevronDownIcon from '@lucide/svelte/icons/chevron-down';
	import XIcon from '@lucide/svelte/icons/x';
	import { fade } from 'svelte/transition';
	import { reducedMotion as motionIsReduced } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS, transitionParams } from '#lib/shell/motion-tokens.ts';
	import { chip as chipMotion, chipFlip } from '#lib/shell/chip-motion.ts';
	import * as Select from '#lib/components/ui/select/index.ts';
	import IconTip from '#lib/shared/ui/icon-tip.svelte';
	import * as Field from '#lib/components/ui/field/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Language, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { hasContextualFilters } from '#lib/shared/workers/contextual-filters.ts';
	import { answerDisplayLabel } from '#lib/shared/workers/answer-path.ts';

	import {
		type ExpansionBranch,
		type ExpansionRefusal,
		type GroupingReading,
		type SubGroupingReading
	} from '../grouping/grouping-types.ts';
	import {
		contextFilterChips,
		contextFilterGroupCount,
		type ContextFilterChip
	} from '../map-contextual-filters.ts';
	import { createGroupingRefusals, expansionRefusalText } from './grouping-refusals.svelte.ts';
	import MapFilterPanel from '../map-filter-panel.svelte';
	import MapHighlightGroup from '../map-highlight-group.svelte';
	import { starterQuery, withStarterRule } from '../map-highlight-query-edit.ts';
	import { describeHighlightQuery } from '../map-highlight-fields.ts';
	import * as Popover from '#lib/components/ui/popover/index.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { Separator } from '#lib/components/ui/separator/index.ts';
	import type { PanZoom } from './map-pan-zoom.svelte.ts';
	import type { MapViewState } from '../map-view-state.svelte.ts';
	import type { SearchResult } from '../map-search-results.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import SavedViewsMenu from '#lib/features/saved-views/saved-views-menu.svelte';
	import type { SavedViews } from '#lib/features/saved-views/saved-views.svelte.ts';

	type Props = {
		panZoom: PanZoom;
		query: string;
		matchCount: number;
		/** The Workers the search names, each marked drawn or hidden by the current view. */
		results: readonly SearchResult[];
		/** A drawn result: select it on the map and move focus to it. */
		onChooseResult: (workerId: string) => void;
		/** A hidden result: open it in Workers without changing the map's conditions. */
		onOpenResultInWorkers: (workerId: string) => void;
		view: MapViewState;
		savedViews: SavedViews;
		attributes: readonly WorkerAttributeDefinition[];
		languages: readonly Language[];
		/** The Workers the complete Highlight query selects, of those drawn; undefined with no complete rule. */
		highlightCount: { matching: number; drawn: number } | undefined;
		/** Availability for every Grouping choice, read from the one ledger. */
		groupingReadings: ReadonlyMap<string, GroupingReading>;
		/**
		 * Whether each secondary choice puts every displayed Worker in one pair.
		 * Undefined means the primary's own refusal explains the fallback, so the choice is
		 * not marked unavailable on the secondary's account.
		 */
		subGroupingReadings: ReadonlyMap<string, SubGroupingReading | undefined>;
		/** The chosen Grouping's reading, with narrowing guidance. */
		activeGroupingReading: GroupingReading | undefined;
		workerNames: ReadonlyMap<string, string>;
		/** The branches the primary Grouping can open or close, in configured order. */
		expansionBranches: readonly ExpansionBranch[];
		/** The refused primary expansion, or null while none was attempted. */
		expansionRefusal: ExpansionRefusal | null;
		/** The same detail for the paired Sub-grouping's Attribute. */
		subExpansionBranches: readonly ExpansionBranch[];
		subExpansionRefusal: ExpansionRefusal | null;
		onToggleExpansion: (answerId: string, expand: boolean) => void;
		onToggleSubExpansion: (answerId: string, expand: boolean) => void;
		onClearGrouping: () => void;
		undo: { label: string } | null;
		onUndo: () => void;
		onDismissUndo: () => void;
		onPauseUndo: () => void;
		onResumeUndo: () => void;
		onReset: () => void;
		/**
		 * Recovers the view: the canvas owns where the dots are drawn, so it does the
		 * centring the reset control asks for.
		 */
		onResetFrame: () => void;
		/** Whether a nonempty map scene is currently drawn; disables Fit when false. */
		hasScene?: boolean;
		onClearFilters: () => void;
		/** The canvas the Filter popover stays inside. */
		boundary: HTMLElement | undefined;
		/** The floating strip's measured height, for the worker card to dock below. */
		stripHeight?: number;
	};

	let {
		panZoom,
		query = $bindable(),
		matchCount,
		results,
		onChooseResult,
		onOpenResultInWorkers,
		view,
		savedViews,
		attributes,
		languages,
		highlightCount,
		groupingReadings,
		subGroupingReadings,
		activeGroupingReading,
		workerNames,
		expansionBranches,
		expansionRefusal,
		subExpansionBranches,
		subExpansionRefusal,
		onToggleExpansion,
		onToggleSubExpansion,
		onClearGrouping,
		undo,
		onUndo,
		onDismissUndo,
		onPauseUndo,
		onResumeUndo,
		onReset,
		onResetFrame,
		hasScene = true,
		onClearFilters,
		boundary,
		stripHeight = $bindable(0)
	}: Props = $props();

	const noneValue = '__none__';
	let zoomOpen = $state(false);
	const zoomPercent = $derived(Math.round((panZoom.zoom / panZoom.framedZoom) * 100));
	let zoomDraft = $state('');
	let zoomError = $state(false);
	let zoomInputElement = $state<HTMLInputElement | null>(null);
	const zoomErrorId = 'map-zoom-percent-error';

	function openZoomPopover(nextOpen: boolean) {
		zoomOpen = nextOpen;
		if (nextOpen) {
			zoomDraft = String(zoomPercent);
			zoomError = false;
			void tick().then(() => {
				zoomInputElement?.focus();
				zoomInputElement?.select();
			});
		} else {
			zoomError = false;
		}
	}

	function applyZoomDraft() {
		const parsed = parseZoomPercent(zoomDraft);
		if (parsed === undefined) {
			zoomError = true;
			zoomInputElement?.focus();
			return;
		}
		zoomError = false;
		panZoom.zoomToPercent(parsed);
		zoomOpen = false;
	}

	let fitConfirmed = $state(false);
	let fitPendingRevision = $state<number | undefined>(undefined);
	let fitConfirmTimer: ReturnType<typeof setTimeout> | undefined;
	let fitSnapshot: { zoom: number; panX: number; panY: number } | undefined;

	function cancelFitConfirmation() {
		if (fitConfirmTimer !== undefined) {
			clearTimeout(fitConfirmTimer);
			fitConfirmTimer = undefined;
		}
		fitConfirmed = false;
		fitPendingRevision = undefined;
		fitSnapshot = undefined;
	}

	function confirmFit() {
		cancelFitConfirmation();
		fitConfirmed = true;
		fitSnapshot = { zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY };
		fitConfirmTimer = setTimeout(() => {
			fitConfirmed = false;
			fitConfirmTimer = undefined;
			fitSnapshot = undefined;
		}, 1200);
	}

	function triggerFit() {
		if (!hasScene) return;
		cancelFitConfirmation();
		onResetFrame();
		if (panZoom.animating) {
			fitPendingRevision = panZoom.revision;
		} else {
			confirmFit();
		}
	}

	$effect(() => {
		const animating = panZoom.animating;
		const revision = panZoom.revision;
		const zoom = panZoom.zoom;
		const panX = panZoom.panX;
		const panY = panZoom.panY;
		if (fitPendingRevision !== undefined) {
			if (revision !== fitPendingRevision) {
				cancelFitConfirmation();
			} else if (!animating) {
				confirmFit();
			}
		} else if (
			fitConfirmed &&
			fitSnapshot &&
			(zoom !== fitSnapshot.zoom || panX !== fitSnapshot.panX || panY !== fitSnapshot.panY)
		) {
			cancelFitConfirmation();
		}
	});

	$effect(() => {
		if (!hasScene) cancelFitConfirmation();
	});

	onDestroy(cancelFitConfirmation);

	/** The undo offer confirms a clear or reset: it fades in, and fades out when it lapses. */
	const offerMotion = $derived(transitionParams(MOTION_MS.base, motionIsReduced()));

	/** The result list shows while the search has text and the organizer has not chosen or dismissed it. */
	let resultsOpen = $state(true);
	let resultsElement = $state<HTMLElement>();
	let searchElement = $state<HTMLInputElement | null>(null);

	function resultButtons(): HTMLElement[] {
		return [...(resultsElement?.querySelectorAll<HTMLElement>('[data-search-result]') ?? [])];
	}

	function searchKey(event: KeyboardEvent) {
		if (event.key === 'ArrowDown' && resultsOpen && results.length > 0) {
			event.preventDefault();
			resultButtons()[0]?.focus();
		} else if (event.key === 'Escape' && query && resultsOpen) {
			event.preventDefault();
			resultsOpen = false;
		}
	}

	function resultKey(event: KeyboardEvent) {
		const items = resultButtons();
		const at = items.indexOf(event.target as HTMLElement);
		if (event.key === 'ArrowDown') {
			event.preventDefault();
			items[Math.min(at + 1, items.length - 1)]?.focus();
		} else if (event.key === 'ArrowUp') {
			event.preventDefault();
			if (at <= 0) searchElement?.focus();
			else items[at - 1]?.focus();
		} else if (event.key === 'Escape') {
			event.preventDefault();
			searchElement?.focus();
		}
	}

	function choose(result: SearchResult) {
		resultsOpen = false;
		if (result.hidden) onOpenResultInWorkers(result.id);
		else onChooseResult(result.id);
	}

	/**
	 * The chip's visible remove control stays 28px; on a coarse pointer the 44px touch
	 * floor around it answers instead, without growing the chip.
	 */
	const chipRemoveHitArea =
		"relative coarse:after:absolute coarse:after:top-1/2 coarse:after:left-1/2 coarse:after:size-tap coarse:after:-translate-x-1/2 coarse:after:-translate-y-1/2 coarse:after:content-['']";

	/** Whether the current ledger would let this choice place every displayed Worker. */
	function isGroupingAvailable(attributeId: string): boolean {
		return groupingReadings.get(attributeId)?.status === 'available';
	}

	const groupItems = $derived([
		{ value: noneValue, label: m.common_none() },
		...view.groupableAttributes
			.filter((attribute) => isGroupingAvailable(attribute.id) || attribute.id === view.groupBy)
			.map((attribute) => ({
				value: attribute.id,
				label: isGroupingAvailable(attribute.id)
					? attribute.name
					: m.mapping_group_option_unavailable({ attribute: attribute.name })
			}))
	]);
	const groupSelection = $derived(view.groupBy === '' ? noneValue : view.groupBy);
	/** Whether the attempted pair could place every displayed Worker in one sub-group. */
	function isSubGroupingAvailable(attributeId: string): boolean {
		const reading = subGroupingReadings.get(attributeId);
		return reading === undefined || reading.status === 'available';
	}

	const subGroupItems = $derived([
		{ value: noneValue, label: m.common_none() },
		...view.subGroupingAttributes
			.filter(
				(attribute) => isSubGroupingAvailable(attribute.id) || attribute.id === view.subGroupBy
			)
			.map((attribute) => ({
				value: attribute.id,
				label: isSubGroupingAvailable(attribute.id)
					? attribute.name
					: m.mapping_group_option_unavailable({ attribute: attribute.name })
			}))
	]);
	const subGroupSelection = $derived(view.subGroupBy === '' ? noneValue : view.subGroupBy);

	const groupLabelOf = (items: { value: string; label: string }[], selection: string) =>
		items.find((item) => item.value === selection)?.label ?? '';
	const groupButtonLabel = $derived.by(() => {
		if (view.groupBy === '') return m.mapping_group_button();
		const group = groupLabelOf(groupItems, groupSelection);
		if (view.subGroupBy === '') return m.mapping_group_selected({ group });
		return m.mapping_group_selected_sub({
			group,
			subGroup: groupLabelOf(subGroupItems, subGroupSelection)
		});
	});

	const attributeById = $derived(new Map(attributes.map((attribute) => [attribute.id, attribute])));

	/** The two chosen readings' Attributes; the refusals read their own copies. */
	const groupingAttribute = $derived(view.groupingAttribute);
	const subGroupingAttribute = $derived(view.subGroupingAttribute);

	const refusals = createGroupingRefusals({
		reading: () => activeGroupingReading,
		view: () => view,
		workerNames: () => workerNames,
		attributeById: () => attributeById
	});

	const expansionRefusalReason = $derived(
		expansionRefusalText(expansionRefusal, groupingAttribute, workerNames)
	);
	const subExpansionRefusalReason = $derived(
		expansionRefusalText(subExpansionRefusal, subGroupingAttribute, workerNames)
	);

	const hasFilters = $derived(
		view.hiddenAssessments.length > 0 ||
			Object.values(view.hiddenValues).some((values) => values.length > 0) ||
			view.hiddenLanguages.length > 0 ||
			hasContextualFilters(view.contextFilters)
	);
	const activeFilterNameCount = $derived(
		Object.values(view.hiddenValues).filter((values) => values.length > 0).length +
			(view.hiddenLanguages.length > 0 ? 1 : 0) +
			contextFilterGroupCount(view.contextFilters, attributes)
	);
	const chips = $derived(
		Object.entries(view.hiddenValues).flatMap(([attributeId, answerIds]) => {
			const attribute = attributeById.get(attributeId);
			return answerIds.map((answerId) => ({
				attributeId,
				value: answerId,
				label: attribute ? answerDisplayLabel(attribute.answers, answerId) : answerId,
				name: attribute?.name ?? attributeId
			}));
		})
	);
	const languageChips = $derived(
		view.hiddenLanguages.map((id) => ({
			id,
			name: languages.find((language) => language.id === id)?.name ?? id
		}))
	);
	/** The active contextual conditions, named by the current vocabulary. */
	const contextChips = $derived(contextFilterChips(view.contextFilters, attributes));

	/** Removes one contextual condition, keeping every other filter as it was. */
	function removeContextChip(chip: ContextFilterChip) {
		if (chip.missing) view.removeContextMissing(chip.attributeId);
		else view.removeContextAnswer(chip.attributeId, chip.value);
	}

	/** The plain-language summary of the complete Highlight rules; '' while there are none. */
	const highlightSummary = $derived(
		describeHighlightQuery(view.highlight, view.highlightVocabulary)
	);

	/** The mounted, polite live region's text: the Highlight's count, once a query is complete. */
	const highlightAnnouncement = $derived(
		highlightSummary !== '' && highlightCount
			? m.mapping_highlight_count({
					matching: highlightCount.matching,
					drawn: highlightCount.drawn
				})
			: ''
	);
</script>

{#snippet expansionRows(
	branches: readonly ExpansionBranch[],
	toggle: (answerId: string, expand: boolean) => void,
	testId: string
)}
	<div class="flex flex-col gap-1" data-testid={testId}>
		<p class="field-label px-1">{m.mapping_expansion_heading()}</p>
		<ul class="flex flex-col gap-0.5">
			{#each branches as branch (branch.answerId)}
				<li class="flex min-h-tap items-center gap-1 md:min-h-8">
					<button
						type="button"
						data-expand-branch={branch.answerId}
						aria-expanded={branch.expanded}
						aria-label={branch.expanded
							? m.mapping_collapse_branch({ answer: branch.label })
							: m.mapping_expand_branch({ answer: branch.label })}
						onclick={() => toggle(branch.answerId, !branch.expanded)}
						class="flex size-tap shrink-0 items-center justify-center rounded-item p-0 text-ink-2 hover:bg-hover hover:text-ink md:size-7"
					>
						<ChevronDownIcon
							class="size-3.5 transition-transform {branch.expanded ? '' : '-rotate-90'}"
						/>
					</button>
					<span class="min-w-0 flex-1 text-sm break-words text-ink">{branch.label}</span>
				</li>
			{/each}
		</ul>
	</div>
{/snippet}

<!-- In-flow reserved strip below the Shell tier, floating overlay above it: on a
     phone the search, zoom and layout controls take their own row instead of
     covering the small drawing area. -->
<div
	data-testid="mapping-control-strip"
	class="map-strip order-1 grid items-center gap-2 p-3 lg:pointer-events-none lg:absolute lg:inset-x-0 lg:top-0 lg:z-10"
	bind:offsetHeight={stripHeight}
>
	<div class="search pointer-events-auto relative min-w-0">
		<SearchIcon
			class="pointer-events-none absolute top-1/2 left-2.5 z-10 size-4 -translate-y-1/2 text-ink-3"
		/>
		<Input
			bind:value={query}
			bind:ref={searchElement}
			oninput={() => (resultsOpen = true)}
			onkeydown={searchKey}
			type="search"
			data-map-worker-search
			placeholder={m.mapping_find_worker()}
			aria-label={m.mapping_find_worker()}
			class="min-h-tap w-full pl-8 md:min-h-9"
			data-material="glass"
		/>
		{#if query}
			<div
				class="absolute top-full left-0 z-20 mt-1 flex w-max max-w-[calc(100vw-1.5rem)] flex-col gap-1"
			>
				<p data-material="glass" class="label num w-max rounded-item px-2 py-1" role="status">
					{matchCount === 0
						? m.mapping_no_matches()
						: matchCount === 1
							? m.mapping_match_one({ count: matchCount })
							: m.mapping_match_other({ count: matchCount })}
				</p>
				{#if resultsOpen && results.length > 0}
					<ul
						bind:this={resultsElement}
						data-testid="map-search-results"
						data-material="glass"
						aria-label={m.mapping_results_label()}
						class="flex max-h-72 w-72 max-w-full flex-col overflow-y-auto rounded-item p-1"
					>
						{#each results as result (result.id)}
							<li>
								<button
									type="button"
									data-search-result={result.id}
									data-hidden={result.hidden ? 'true' : undefined}
									aria-label={result.hidden
										? m.mapping_result_aria_hidden({
												name: result.name,
												detail: [assessmentLabel(result.assessment), result.detail]
													.filter(Boolean)
													.join(', ')
											})
										: m.mapping_result_aria_drawn({
												name: result.name,
												detail: [assessmentLabel(result.assessment), result.detail]
													.filter(Boolean)
													.join(', ')
											})}
									onkeydown={resultKey}
									onclick={() => choose(result)}
									class="flex min-h-tap w-full flex-col items-start rounded-item px-2 py-1 text-left hover:bg-hover focus-visible:bg-hover md:min-h-9"
								>
									<span class="text-sm break-words text-ink">{result.name}</span>
									<span class="label text-ink-3">
										{[assessmentLabel(result.assessment), result.detail]
											.filter(Boolean)
											.join(' · ')} · {result.hidden
											? m.mapping_result_hidden()
											: m.mapping_result_drawn()}
									</span>
									{#if result.hidden}
										<span class="label text-ink-2 underline">{m.mapping_open_in_workers()}</span>
									{/if}
								</button>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		{/if}
		{#if highlightAnnouncement !== ''}
			<p
				data-testid="highlight-key"
				aria-hidden="true"
				class={[
					'label num pointer-events-none absolute left-0 w-max px-2 text-ink-3',
					query ? 'top-[calc(100%+2.25rem)]' : 'top-[calc(100%+0.25rem)]'
				]}
			>
				{highlightAnnouncement}
			</p>
		{/if}
		<!-- Mounted outside the condition, so a completed Highlight announces its count. -->
		<p class="sr-only" aria-live="polite">{highlightAnnouncement}</p>
	</div>

	<!-- One row that never grows: the chips scroll sideways instead of wrapping, so the
	     strip keeps its height and the drawing below does not shift as filters come and go. -->
	<div
		data-testid="mapping-chip-row"
		class="chips pointer-events-auto -my-1 flex min-w-0 [scrollbar-width:thin] items-center gap-2 overflow-x-auto py-1 [&>*]:shrink-0"
	>
		{#each chips as chip (`${chip.attributeId}:${chip.value}`)}
			<span
				transition:chipMotion={{ reduced: motionIsReduced() }}
				animate:chipFlip={{ reduced: motionIsReduced() }}
				data-material="glass"
				class="pointer-events-auto inline-flex min-h-tap items-center gap-1 rounded-full pr-1 pl-3 text-sm md:min-h-9"
			>
				{m.mapping_hiding({ label: chip.label })}
				<Button
					variant="ghost"
					size="icon-sm"
					class={`size-7 rounded-full p-0 hover:bg-hover ${chipRemoveHitArea}`}
					aria-label={m.mapping_show_workers_again({ label: chip.label })}
					onclick={() => view.toggleValue(chip.attributeId, chip.value)}
				>
					<XIcon />
				</Button>
			</span>
		{/each}

		{#each languageChips as chip (chip.id)}
			<span
				transition:chipMotion={{ reduced: motionIsReduced() }}
				animate:chipFlip={{ reduced: motionIsReduced() }}
				data-material="glass"
				class="pointer-events-auto inline-flex min-h-tap items-center gap-1 rounded-full pr-1 pl-3 text-sm md:min-h-9"
			>
				{m.mapping_hiding_language({ language: chip.name })}
				<Button
					variant="ghost"
					size="icon-sm"
					class={`size-7 rounded-full p-0 hover:bg-hover ${chipRemoveHitArea}`}
					aria-label={m.mapping_show_language_speakers_again({ language: chip.name })}
					onclick={() => view.toggleLanguage(chip.id)}
				>
					<XIcon />
				</Button>
			</span>
		{/each}

		{#each contextChips as chip (chip.key)}
			<span
				transition:chipMotion={{ reduced: motionIsReduced() }}
				animate:chipFlip={{ reduced: motionIsReduced() }}
				data-testid="context-filter-chip"
				data-attribute-id={chip.attributeId}
				data-value={chip.value}
				data-missing={chip.missing ? 'true' : undefined}
				data-material="glass"
				class="pointer-events-auto inline-flex min-h-tap items-center gap-1 rounded-full pr-1 pl-3 text-sm md:min-h-9"
			>
				{#if chip.attribute}<span class="text-ink-3">{chip.attribute}:</span>{/if}
				{chip.label}
				{#if chip.description}
					<span class="text-ink-3">({chip.description})</span>
				{/if}
				<Button
					variant="ghost"
					size="icon-sm"
					class={`size-7 rounded-full p-0 hover:bg-hover ${chipRemoveHitArea}`}
					aria-label={m.mapping_stop_filtering({ label: chip.label })}
					onclick={() => removeContextChip(chip)}
				>
					<XIcon />
				</Button>
			</span>
		{/each}

		{#if undo}
			<div
				transition:fade={offerMotion}
				data-material="glass"
				class="pointer-events-auto flex items-center gap-2 rounded-item px-3 py-1"
			>
				<p class="label num text-ink-3" role="status" aria-live="polite">{undo.label}</p>
				<Button
					variant="outline"
					size="sm"
					class="min-h-tap md:min-h-9"
					onclick={onUndo}
					onmouseenter={onPauseUndo}
					onmouseleave={onResumeUndo}
					onfocus={onPauseUndo}
					onblur={onResumeUndo}
				>
					{m.common_undo()}
				</Button>
				<Button
					variant="ghost"
					size="sm"
					class="min-h-tap md:min-h-9"
					onclick={onDismissUndo}
					aria-label={m.mapping_dismiss_report()}
					onmouseenter={onPauseUndo}
					onmouseleave={onResumeUndo}
					onfocus={onPauseUndo}
					onblur={onResumeUndo}
				>
					{m.mapping_dismiss()}
				</Button>
			</div>
		{/if}
	</div>

	<div
		class="tools pointer-events-auto flex min-w-0 flex-wrap items-center rounded-control border border-rule-strong"
		data-material="glass"
	>
		<SavedViewsMenu
			views={savedViews}
			{boundary}
			glass
			class="min-h-tap border-transparent px-2 md:min-h-9"
		/>

		<MapFilterPanel
			{view}
			{attributes}
			{languages}
			{attributeById}
			{boundary}
			{hasFilters}
			{activeFilterNameCount}
			{onReset}
			{onClearFilters}
		/>

		{#if view.groupableAttributes.length > 0}
			<Popover.Root>
				<Popover.Trigger>
					{#snippet child({ props })}
						<Button
							{...props}
							variant="outline"
							size="sm"
							data-material="glass"
							data-active={view.groupBy !== ''}
							title={groupButtonLabel}
							class="min-h-tap min-w-0 border-transparent px-2 md:min-h-9"
						>
							<GroupIcon />
							<span class="max-w-52 truncate">{groupButtonLabel}</span>
						</Button>
					{/snippet}
				</Popover.Trigger>
				<Popover.Content
					align="start"
					sideOffset={4}
					collisionBoundary={boundary}
					class="w-72 max-w-full gap-3 rounded-surface bg-panel p-3 shadow-[var(--surface-shadow)]"
				>
					<div class="flex flex-col gap-1">
						<Field.FieldLabel for="map-group-by" class="field-label px-1"
							>{m.mapping_group_by()}</Field.FieldLabel
						>
						<Select.Root
							type="single"
							items={groupItems}
							value={groupSelection}
							onValueChange={(value) => (view.groupBy = value === noneValue ? '' : value)}
						>
							<Select.Trigger id="map-group-by" class="min-h-tap w-full md:min-h-9">
								<Select.Value />
							</Select.Trigger>
							<Select.Content>
								<Select.Group>
									{#each groupItems as item (item.value)}
										<Select.Item value={item.value} label={item.label}>{item.label}</Select.Item>
									{/each}
								</Select.Group>
							</Select.Content>
						</Select.Root>
					</div>
					{#if expansionBranches.length > 0}
						{@render expansionRows(expansionBranches, onToggleExpansion, 'map-expansion-primary')}
					{/if}
					{#if expansionRefusal}
						<p data-testid="map-expansion-refusal" role="status" class="text-sm text-ink">
							{expansionRefusalReason}
						</p>
					{/if}
					{#if refusals.groupingRefusal && groupingAttribute}
						<div
							data-testid="map-grouping-status"
							role="status"
							class="flex flex-col gap-1 border-t border-rule pt-2 text-sm"
						>
							<p class="text-ink-2">
								{m.mapping_group_fallback({ attribute: groupingAttribute.name })}
							</p>
							<p class="text-ink" data-testid="map-grouping-reason">{refusals.groupingReason}</p>
							{#if refusals.groupingSuggestions.length > 0}
								<p class="text-ink-2">{m.mapping_group_narrow_hint()}</p>
								<ul class="flex flex-col gap-1">
									{#each refusals.groupingSuggestions as suggestion (suggestion.key)}
										<li data-testid="map-grouping-suggestion" class="text-ink">
											{suggestion.label}
										</li>
									{/each}
								</ul>
							{/if}
							<Button
								variant="outline"
								size="sm"
								class="min-h-tap self-start md:min-h-9"
								onclick={onClearGrouping}>{m.mapping_group_clear()}</Button
							>
						</div>
					{/if}
					{#if view.canSubGroup}
						<div class="flex flex-col gap-1">
							<Field.FieldLabel for="map-sub-group-by" class="field-label px-1"
								>{m.mapping_sub_group_by()}</Field.FieldLabel
							>
							<Select.Root
								type="single"
								items={subGroupItems}
								value={subGroupSelection}
								disabled={view.groupingAttribute === undefined}
								onValueChange={(value) => (view.subGroupBy = value === noneValue ? '' : value)}
							>
								<Select.Trigger id="map-sub-group-by" class="min-h-tap w-full md:min-h-9">
									<Select.Value />
								</Select.Trigger>
								<Select.Content>
									<Select.Group>
										{#each subGroupItems as item (item.value)}
											<Select.Item value={item.value} label={item.label}>{item.label}</Select.Item>
										{/each}
									</Select.Group>
								</Select.Content>
							</Select.Root>
						</div>
						{#if subExpansionBranches.length > 0}
							{@render expansionRows(
								subExpansionBranches,
								onToggleSubExpansion,
								'map-expansion-secondary'
							)}
						{/if}
						{#if subExpansionRefusal}
							<p data-testid="map-sub-expansion-refusal" role="status" class="text-sm text-ink">
								{subExpansionRefusalReason}
							</p>
						{/if}
						{#if refusals.subGroupingRefusal && groupingAttribute && subGroupingAttribute}
							<div
								data-testid="map-sub-grouping-status"
								role="status"
								class="flex flex-col gap-1 border-t border-rule pt-2 text-sm"
							>
								<p class="text-ink-2">
									{m.mapping_sub_group_fallback({
										attribute: groupingAttribute.name,
										subAttribute: subGroupingAttribute.name
									})}
								</p>
								<p class="text-ink" data-testid="map-sub-grouping-reason">
									{refusals.subGroupingReason}
								</p>
								{#if refusals.subGroupingSuggestions.length > 0}
									<p class="text-ink-2">{m.mapping_group_narrow_hint()}</p>
									<ul class="flex flex-col gap-1">
										{#each refusals.subGroupingSuggestions as suggestion (suggestion.key)}
											<li data-testid="map-sub-grouping-suggestion" class="text-ink">
												{suggestion.label}
											</li>
										{/each}
									</ul>
								{/if}
							</div>
						{/if}
					{/if}
				</Popover.Content>
			</Popover.Root>
		{/if}
		<Popover.Root
			onOpenChange={(open) => {
				if (open) view.setHighlight(withStarterRule(view.highlight));
			}}
		>
			<Popover.Trigger>
				{#snippet child({ props })}
					<Button
						{...props}
						variant="outline"
						size="sm"
						data-material="glass"
						data-testid="highlight-trigger"
						data-active={highlightSummary !== ''}
						class="min-h-tap border-transparent px-2 md:min-h-9"
					>
						<HighlighterIcon />
						{m.mapping_highlight()}
					</Button>
				{/snippet}
			</Popover.Trigger>
			<Popover.Content
				align="start"
				sideOffset={4}
				collisionBoundary={boundary}
				class="max-h-[min(32rem,70vh)] w-[22rem] max-w-full gap-3 overflow-y-auto rounded-surface bg-panel p-3 shadow-[var(--surface-shadow)]"
			>
				<div class="flex items-center justify-between gap-2">
					<p class="field-label px-1">{m.mapping_highlight()}</p>
					<Button
						variant="ghost"
						size="sm"
						class="min-h-tap md:min-h-9"
						data-testid="highlight-clear"
						onclick={() => {
							view.clearHighlight();
							view.setHighlight(starterQuery());
						}}>{m.mapping_highlight_clear()}</Button
					>
				</div>
				<MapHighlightGroup
					root={view.highlight}
					group={view.highlight}
					level={1}
					vocabulary={view.highlightVocabulary}
					onChange={(next) => view.setHighlight(next)}
				/>
				<p class="text-sm text-ink-3">{m.mapping_highlight_help()}</p>
			</Popover.Content>
		</Popover.Root>
	</div>
	<div
		class="zoom pointer-events-auto flex h-tap items-center rounded-control border border-rule-strong p-px md:h-9"
		data-material="glass"
	>
		<IconTip label={m.mapping_zoom_out()}>
			{#snippet child({ props })}
				<Button
					{...props}
					variant="ghost"
					size="icon-sm"
					class="size-auto h-full min-h-tap w-tap p-0 hover:bg-hover md:min-h-0 md:w-9"
					aria-label={m.mapping_zoom_out()}
					onclick={() => panZoom.zoomOut()}
				>
					<ZoomOutIcon />
				</Button>
			{/snippet}
		</IconTip>
		<Popover.Root open={zoomOpen} onOpenChange={openZoomPopover}>
			<Popover.Trigger>
				{#snippet child({ props })}
					<Button
						{...props}
						variant="ghost"
						size="sm"
						class="num h-full w-12 px-1 text-xs"
						aria-label={m.mapping_zoom_level({ percent: zoomPercent })}
					>
						{zoomPercent}%
					</Button>
				{/snippet}
			</Popover.Trigger>
			<Popover.Content
				collisionBoundary={boundary}
				class="flex w-36 max-w-[calc(100vw-1.5rem)] flex-col gap-1 p-1.5"
			>
				<form
					class="flex flex-col gap-1"
					onsubmit={(event) => {
						event.preventDefault();
						applyZoomDraft();
					}}
				>
					<div class="relative flex items-center">
						<Input
							bind:ref={zoomInputElement}
							type="text"
							inputmode="numeric"
							aria-label={m.mapping_zoom_percentage()}
							aria-invalid={zoomError ? 'true' : undefined}
							aria-describedby={zoomError ? zoomErrorId : undefined}
							class="num h-8 pr-6 text-right text-xs"
							bind:value={zoomDraft}
							oninput={() => {
								if (zoomError) zoomError = false;
							}}
							onkeydown={(event) => {
								if (event.key === 'Escape') {
									event.stopPropagation();
									zoomOpen = false;
								}
							}}
						/>
						<span
							aria-hidden="true"
							class="pointer-events-none absolute right-2 text-xs text-ink-3"
						>
							%
						</span>
					</div>
					{#if zoomError}
						<p id={zoomErrorId} role="alert" class="text-danger px-0.5 text-[0.6875rem]">
							{m.mapping_zoom_range_error()}
						</p>
					{/if}
					<div class="flex flex-col gap-0">
						{#each [50, 75, 100, 150, 200, 300, 400] as percent (percent)}
							<Button
								type="button"
								variant="ghost"
								size="sm"
								class="num justify-end aria-pressed:bg-chip"
								aria-pressed={zoomPercent === percent}
								onclick={() => {
									panZoom.zoomToPercent(percent);
									zoomOpen = false;
								}}>{percent}%</Button
							>
						{/each}
					</div>
					<Button type="submit" variant="default" size="sm" class="mt-0.5 h-7 w-full text-xs">
						{m.mapping_zoom_apply()}
					</Button>
				</form>
			</Popover.Content>
		</Popover.Root>
		<IconTip label={m.mapping_zoom_in()}>
			{#snippet child({ props })}
				<Button
					{...props}
					variant="ghost"
					size="icon-sm"
					class="size-auto h-full min-h-tap w-tap p-0 hover:bg-hover md:min-h-0 md:w-9"
					aria-label={m.mapping_zoom_in()}
					onclick={() => panZoom.zoomIn()}
				>
					<ZoomInIcon />
				</Button>
			{/snippet}
		</IconTip>
		<Separator orientation="vertical" class="h-5" />
		<IconTip label={m.mapping_reset_zoom()}>
			{#snippet child({ props })}
				<Button
					{...props}
					variant="ghost"
					size="icon-sm"
					class="size-auto h-full min-h-tap w-tap p-0 hover:bg-hover md:min-h-0 md:w-9"
					aria-label={m.mapping_reset_zoom()}
					disabled={!hasScene}
					data-fit-confirmed={fitConfirmed ? 'true' : undefined}
					onclick={triggerFit}
				>
					{#if fitConfirmed}
						<CheckIcon class="size-4" />
					{:else}
						<MaximizeIcon />
					{/if}
				</Button>
			{/snippet}
		</IconTip>
	</div>
	<!-- Button and keyboard zoom state their level; wheel and drag zoom stay silent. -->
	<p class="sr-only" aria-live="polite">
		{fitConfirmed
			? m.mapping_map_fitted()
			: panZoom.announcedZoom === undefined
				? ''
				: m.mapping_zoom_level({ percent: panZoom.announcedZoom })}
	</p>
	{#if refusals.groupingRefusal && groupingAttribute}
		<div
			data-testid="map-grouping-fallback"
			data-material="glass"
			role="status"
			class="pointer-events-auto col-span-full flex w-full items-center gap-2 rounded-item px-3 py-1 text-sm"
		>
			<span class="flex-1">{m.mapping_group_fallback({ attribute: groupingAttribute.name })}</span>
			<Button variant="ghost" size="sm" class="min-h-tap md:min-h-9" onclick={onClearGrouping}>
				{m.mapping_group_clear()}
			</Button>
		</div>
	{/if}
</div>

<style>
	.map-strip {
		grid-template-columns: clamp(10rem, 22%, 17rem) minmax(0, 1fr) auto auto;
		grid-template-areas: 'search chips tools zoom';
	}
	.search {
		grid-area: search;
	}
	.chips {
		grid-area: chips;
	}
	.tools {
		grid-area: tools;
	}
	.zoom {
		grid-area: zoom;
		justify-self: end;
	}
	.tools :global(button) {
		min-height: calc(var(--tap-target) - 2px);
		background: transparent;
		backdrop-filter: none;
	}
	.tools :global(button:is(:hover, [aria-expanded='true'])) {
		background: var(--hover);
	}
	.tools :global(button[data-active='true']) {
		background: var(--chip);
		font-weight: 600;
	}
	@media (width >= 48rem) {
		.tools :global(button) {
			min-height: calc(2.25rem - 2px);
		}
	}
	@container (41rem <= width < 53rem) {
		.map-strip {
			grid-template-columns: minmax(8rem, 1fr) auto auto;
			grid-template-areas: 'search tools zoom' 'chips chips chips';
		}
		.chips:empty {
			display: none;
		}
		.map-strip:has(.chips:empty) {
			grid-template-areas: 'search tools zoom';
		}
		.tools :global(button) {
			padding-inline: 0.375rem;
		}
		.tools :global(svg) {
			display: none;
		}
		.tools :global(button[title] span) {
			max-width: clamp(7rem, 100cqw - 31rem, 13rem);
		}
	}
	@container (width < 41rem) {
		.map-strip {
			grid-template-columns: minmax(0, 1fr) auto;
			grid-template-areas: 'search zoom' 'tools tools' 'chips chips';
		}
		.tools {
			justify-self: stretch;
		}
		.tools :global(button) {
			flex: 1 1 auto;
		}
		.chips:empty {
			display: none;
		}
		.map-strip:has(.chips:empty) {
			grid-template-areas: 'search zoom' 'tools tools';
		}
	}
	@container (width < 28rem) {
		.map-strip {
			gap: 0.375rem;
			padding: 0.5rem;
		}
		.tools {
			justify-self: stretch;
		}
		.tools :global(button) {
			flex: 1 1 auto;
			padding-inline: 0.25rem;
		}
		.tools :global(svg) {
			display: none;
		}
		.zoom :global(button) {
			min-width: var(--tap-target);
		}
	}
</style>
