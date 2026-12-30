<script lang="ts">
	import { workspaceSurface } from '#lib/shared/ui/panel-styles.ts';
	/**
	 * The Mapping page body: it builds the graph model, holds the view state, and hands
	 * both to the canvas.
	 */
	import { goto } from '$app/navigation';
	import { resolve } from '$app/paths';
	import { page } from '$app/state';
	import { searchResults } from '../map-search-results.ts';
	import type { PersonPartition } from '#lib/shared/workers/person-state.svelte.ts';
	import { onDestroy, onMount, tick, untrack } from 'svelte';
	import { MediaQuery, SvelteMap, SvelteSet } from 'svelte/reactivity';
	import { assessmentOptions, type Worker } from '#lib/domain-vocabulary.ts';
	import type { Agitation, Language, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { formatAttributeValue } from '#lib/shared/text/format.ts';
	import { toPopulationFilters } from '#lib/shared/workers/contextual-filters.ts';
	import { heldIds, storesList } from '#lib/shared/workers/select-mode.ts';
	import { selectWorkerPopulation } from '#lib/shared/workers/worker-population.ts';
	import { assessmentColorFor } from '../../../shared/workers/assessment.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { isAppLocked } from '#lib/shared/app/app-lock.svelte.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { NO_VALUE_REGION } from '#lib/shared/workers/region-identity.ts';
	import { assessmentCounts } from '../map-reading.ts';
	import { dotSizeKeyGeometry } from '../dot-size-key.ts';
	import { evaluateHighlightQuery } from '../map-highlight-query.ts';
	import {
		MapViewState,
		readMapViewSnapshot,
		type MapViewCapture
	} from '../map-view-state.svelte.ts';
	import {
		deriveVisibleGraph,
		dossierNeighbours,
		isolateDrawnLinkIds,
		isolateNeighbourhood
	} from '../map-view-model.ts';
	import { contextFilterLabels } from '../map-contextual-filters.ts';
	import { createLabCamera } from './map-camera.svelte.ts';
	import { createMapGrouping } from './map-grouping-model.svelte.ts';
	import { createUndoOffer } from './map-undo-offer.svelte.ts';
	import { buildGroupingPlacement } from '../grouping/grouping-placement.ts';
	import { buildWorkerGraph, type WorkerGraphNode } from '../engine/graph.ts';
	import { buildSolverGraph, type SolverGroupingSpec } from '../solver/network-graph.ts';
	import { createMapSolver, DEFAULT_LAYOUT_CONFIG } from '../solver/solver-client.ts';
	import { createMapSolverController } from './map-solver-controller.svelte.ts';
	import type { LayoutConfig } from '../solver/types.ts';
	import { edgeKey } from '../renderer/geometry.ts';
	import MapLabCanvas from './map-canvas.svelte';
	import MapToolbar from './map-toolbar.svelte';
	import WorkerDossier from '../worker-dossier.svelte';
	import MapTable from '../map-table.svelte';
	import { mapEmptyKind, mapScope } from '../map-scope.ts';
	import { recentRelationship } from '#lib/shared/workers/recent-relationship.svelte.ts';
	import { createSavedViews, storedViews } from '#lib/features/saved-views/saved-views.svelte.ts';
	import SavedViewReviewDialog from '#lib/features/saved-views/saved-view-review-dialog.svelte';
	import {
		captureMappingView,
		mappingViewToSnapshot
	} from '#lib/features/saved-views/mapping-view-state.ts';

	type Props = {
		workers: readonly Worker[];
		attributes: readonly WorkerAttributeDefinition[];
		/** What a Worker's card and tooltip list: `attributes` and the text ones. */
		cardAttributes: readonly WorkerAttributeDefinition[];
		languages: readonly Language[];
		agitations: readonly Agitation[];
		/** The private person-specific partition of the active Worksite. */
		person: PersonPartition;
	};

	let { workers, attributes, cardAttributes, languages, agitations, person }: Props = $props();

	const view = new MapViewState(
		untrack(() => ({
			attributes,
			languages,
			agitations,
			person,
			// The address itself, not `page.url`: after Back to an entry rewritten in place,
			// `page.url` can still be the entry's earlier address, and the legend would then
			// disagree with the URL.
			initial: readMapViewSnapshot(new URLSearchParams(window.location.search), attributes)
		}))
	);
	/**
	 * Saved Mapping views. Opening one sets the map's own question (it rides the address
	 * through the view state); the toolbar search, the selected Worker, Isolate, the camera
	 * and manual positions stay the organizer's and are never stored.
	 */
	const savedViews = createSavedViews({
		kind: 'mapping',
		api: storedViews,
		vocabulary: () => ({ attributes, languages, agitations }),
		capture: () => ({ version: 1, kind: 'mapping', mapping: captureMappingView(view.capture()) }),
		apply: (snapshot) => {
			if (!snapshot.mapping) return;
			view.restore({
				...mappingViewToSnapshot(snapshot.mapping, view.isolated),
				query: view.query,
				selected: view.selectedId
			});
		}
	});
	const camera = createLabCamera();
	onDestroy(() => camera.dispose());
	/** At the floating breakpoint the keys ride over the canvas in their glass chrome. */
	const floatingChrome = new MediaQuery('min-width: 1024px');
	const floatingGutter = 12;

	// A restored `x`/`xs` list the current configuration cannot honour is rewritten to
	// the applied detail once, after the router and the first effect flush are ready.
	onMount(() => {
		void tick().then(() => view.canonicalizeAddress());
	});

	let canvasElement: HTMLElement | undefined = $state();
	let previewId = $state('');
	let stripHeight = $state(0);
	let keyHeight = $state(0);
	let keyWidth = $state(0);
	let dotKeyHeight = $state(0);
	let dotKeyWidth = $state(0);

	const graph = $derived(buildWorkerGraph(workers));
	const adjacency = $derived.by(() => {
		const map = new SvelteMap<string, SvelteSet<string>>();
		for (const node of graph.nodes) map.set(node.id, new SvelteSet());
		for (const link of graph.links) {
			map.get(link.source)?.add(link.target);
			map.get(link.target)?.add(link.source);
		}
		return map;
	});

	const workerById = $derived(new Map(workers.map((worker) => [worker.id, worker])));
	const worksiteId = $derived((page.data as { worksite?: { id?: string } })?.worksite?.id ?? '');
	let lastWorksiteId = '';
	$effect(() => {
		const id = worksiteId;
		if (lastWorksiteId && lastWorksiteId !== id) {
			recentRelationship.clearWorksite(lastWorksiteId);
		}
		lastWorksiteId = id;
	});
	const selectedWorker = $derived(view.selectedId ? workerById.get(view.selectedId) : undefined);
	const selectedNeighbours = $derived(
		dossierNeighbours(
			view.selectedId,
			adjacency,
			new Map(graph.nodes.map((node) => [node.id, node]))
		)
	);

	const baseCounts = $derived(assessmentCounts(workers));

	/**
	 * The map's population: the shared projection selects the same distinct Workers
	 * the Workers view selects for the same conditions. Every condition is read on the
	 * Worker itself, so a Multi-Select holding several answers still leaves the person
	 * once — the graph and the Map table are built from Workers.
	 */
	const populationFilters = $derived(toPopulationFilters(view.contextFilters));
	const population = $derived(selectWorkerPopulation(workers, attributes, populationFilters));
	const populationIds = $derived(new Set(population.workers.map((worker) => worker.id)));

	function isFilteredOut(worker: Worker): boolean {
		if (!populationIds.has(worker.id)) return true;
		if (view.hiddenAssessments.includes(worker.assessment)) return true;

		for (const attribute of attributes) {
			const hidden = view.hiddenValues[attribute.id];
			if (!hidden || hidden.length === 0) continue;

			const held = heldIds(worker.attributes[attribute.id]);
			if (!storesList(attribute)) {
				if (held.length > 0 && hidden.includes(held[0])) return true;
			} else if (held.length > 0 && held.every((id) => hidden.includes(id))) {
				return true;
			}
		}

		if (
			worker.languages.length > 0 &&
			worker.languages.every((id) => view.hiddenLanguages.includes(id))
		) {
			return true;
		}

		return false;
	}

	/**
	 * The selected Worker's neighbourhood, partitioned once: the two-hop set the
	 * map is narrowed to, and the second degree the canvas ghosts.
	 */
	const isolatedNeighbourhood = $derived(
		isolateNeighbourhood(adjacency, view.selectedId, view.isolated)
	);

	const isolatedKeptIds = $derived(isolatedNeighbourhood?.keptIds);
	const ghostedIds = $derived(isolatedNeighbourhood?.secondDegree ?? new Set<string>());

	const filteredIds = $derived(new Set(workers.filter(isFilteredOut).map((worker) => worker.id)));

	$effect(() => {
		if (view.selectedId && filteredIds.has(view.selectedId)) view.select('');
	});

	/** The filter groups currently hiding workers, for the empty state's explanation. */
	const activeFilterLabels = $derived.by(() => {
		const labels: string[] = [];
		if (view.hiddenAssessments.length > 0) labels.push(m.mapping_table_assessment());
		for (const [attributeId, values] of Object.entries(view.hiddenValues)) {
			if (values.length === 0) continue;
			labels.push(
				attributes.find((attribute) => attribute.id === attributeId)?.name ?? attributeId
			);
		}
		if (view.hiddenLanguages.length > 0) labels.push(m.domain_language());
		// The contextual conditions narrow the same population; the empty map names the
		// questions that took every Worker out.
		labels.push(...contextFilterLabels(view.contextFilters, attributes));
		return labels;
	});

	/** The Workers outside the Isolate neighbourhood, which the map does not draw. */
	const isolatedOutsideIds = $derived(
		isolatedKeptIds === undefined
			? new Set<string>()
			: new Set(
					workers.filter((worker) => !isolatedKeptIds.has(worker.id)).map((worker) => worker.id)
				)
	);

	const highlightIds = $derived(evaluateHighlightQuery(view.highlight, workers, attributes));

	/**
	 * What the grouping eligibility ledger checks: the filtered workers alone, so Isolate
	 * never changes grouping eligibility.
	 */
	const layoutGraph = $derived.by(() => deriveVisibleGraph(graph.nodes, graph.links, filteredIds));

	/** Grouping for the whole map: its readings, branches, refusals and the solver's projection. */
	const grouping = createMapGrouping({
		view,
		workers: () => workers,
		attributes: () => attributes,
		layoutNodes: () => layoutGraph.nodes,
		populationFilters: () => populationFilters
	});
	/** The grouping's own list, with the text Attributes back in their configured places. */
	const tooltipAttributes = $derived(
		cardAttributes.map(
			(attribute) =>
				grouping.tooltipAttributes.find((candidate) => candidate.id === attribute.id) ?? attribute
		)
	);

	const workerNames = $derived(new Map(workers.map((worker) => [worker.id, worker.name])));

	/** What the map draws: the layout set narrowed by the Isolate focus. */
	const excludedIds = $derived(new Set([...filteredIds, ...isolatedOutsideIds]));

	/**
	 * The Relationships Isolate keeps: its own neighbourhood's, second↔second left
	 * out. Undefined outside Isolate, when every filtered Relationship is drawn.
	 */
	const isolatedLinkIds = $derived(
		isolatedNeighbourhood ? isolateDrawnLinkIds(graph.links, isolatedNeighbourhood) : undefined
	);

	const visibleGraph = $derived.by(() => {
		const visible = deriveVisibleGraph(graph.nodes, graph.links, excludedIds);
		if (!isolatedLinkIds) return visible;

		return {
			nodes: visible.nodes,
			links: visible.links.filter((link) => isolatedLinkIds.has(link.id))
		};
	});

	/** The same drawn Workers, carrying their projected region key for the layout. */
	const projectedVisibleNodes = $derived(
		visibleGraph.nodes.map((node) => grouping.projectedNodesById.get(node.id) ?? node)
	);

	const scopeInput = $derived({
		total: workers.length,
		layoutCount: grouping.projectedLayoutNodes.length,
		visibleCount: projectedVisibleNodes.length,
		isolatedInEffect: view.isolatedInEffect
	});
	const emptyKind = $derived(mapEmptyKind(scopeInput));
	const scope = $derived(mapScope(scopeInput));

	const searchResultList = $derived(
		searchResults({
			query: view.query,
			workers,
			attributes,
			drawnIds: new Set(projectedVisibleNodes.map((node) => node.id))
		})
	);

	/** How many drawn Workers the complete Highlight query selects, out of the drawn total. */
	const highlightCount = $derived(
		highlightIds === undefined
			? undefined
			: {
					matching: projectedVisibleNodes.filter((node) => highlightIds.has(node.id)).length,
					drawn: projectedVisibleNodes.length
				}
	);

	/**
	 * Edges hidden under Isolate (second-degree rim ties between two ghosted workers,
	 * plus anything outside the neighbourhood).
	 */
	const hiddenEdgeSet = $derived.by(() => {
		if (!isolatedLinkIds) return new Set<string>();
		return new Set(
			graph.links
				.filter((link) => !isolatedLinkIds.has(link.id))
				.map((link) => edgeKey(link.source, link.target))
		);
	});

	const searchMatchIds = $derived(
		view.query.trim().length > 0 ? new Set(searchResultList.matchedIds) : undefined
	);

	function handleSelect(workerId: string) {
		view.select(workerId);
	}

	/** A drawn search result becomes the selection (never a toggle off) and takes focus. */
	function chooseResult(workerId: string, reveal: (id: string) => void) {
		view.selectedId = workerId;
		void tick().then(() => {
			if (view.selectedId !== workerId) return;
			canvasElement
				?.querySelector<HTMLElement>(`[data-node-id="${CSS.escape(workerId)}"]`)
				?.focus({ preventScroll: true });
			reveal(workerId);
		});
	}

	/** A hidden result opens in Workers; no filter, grouping or Isolate changes on the way. */
	function openResultInWorkers(workerId: string) {
		person.workersSelectedId = workerId;
		void goto(resolve('/workers'));
	}

	/**
	 * Escape closes the worker card from anywhere in the map's chrome (the card
	 * itself, or focus nowhere), not only from a node. Focus goes back to the node
	 * if it is still drawn, else to the canvas. Keys the map or an open control
	 * already took (defaultPrevented) and text fields are left alone.
	 */
	function handleEscape(event: KeyboardEvent) {
		if (event.key !== 'Escape' || event.defaultPrevented || !selectedWorker) return;
		const target = event.target;
		if (target instanceof Element) {
			if (
				target.closest(
					'input, textarea, select, [role="listbox"], [role="dialog"], [aria-expanded="true"]'
				)
			)
				return;
			if (target !== document.body && !canvasElement?.contains(target)) return;
		}
		const id = selectedWorker.id;
		view.select('');
		void tick().then(() => {
			const node = canvasElement?.querySelector<HTMLElement>(`[data-node-id="${CSS.escape(id)}"]`);
			(node ?? canvasElement?.querySelector<HTMLElement>('[role="application"]'))?.focus();
		});
	}

	/** The last clear or reset, held briefly so a wrong click can be taken back. */
	const undo = createUndoOffer<MapViewCapture>({
		capture: () => view.capture(),
		restore: (snapshot) => view.restore(snapshot)
	});
	onDestroy(() => undo.dispose());

	function runClearFilters() {
		undo.offer(m.mapping_undo_filters_cleared());
		view.clearFilters();
	}

	/** The explicit clear: the unavailable Grouping leaves state and address. */
	function clearGrouping() {
		view.clearGrouping();
	}

	function runReset() {
		undo.offer(m.mapping_undo_view_reset());
		view.reset();
		camera.resetView();
	}

	let freeAspect = $state<number | undefined>(undefined);
	// Initial readiness stays true across later resizes and user-driven reframing.
	let mapReady = $state(false);

	function localizeRegionLabel(
		region: { key: string; label: string },
		attribute: WorkerAttributeDefinition
	): string {
		if (region.key !== NO_VALUE_REGION) return region.label;
		const base = m.mapping_no_answer_attribute({ attribute: attribute.name });
		const collides = attribute.answers.some((answer) => answer.value === base);
		return collides ? `${base} (No selection)` : base;
	}

	/**
	 * Full-worksite placement for the active grouping (M4/M5):
	 * - Free mode places every worker in the worksite regardless of active filters.
	 * - Valid Grouped / Sub-grouped mode places every worker in the worksite that has a
	 *   single unambiguous placement (including filtered-out workers), so toggling filters
	 *   within a valid grouping never shifts world coordinates.
	 */
	const solverPlacement = $derived.by(
		(): { nodes: readonly WorkerGraphNode[]; grouping?: SolverGroupingSpec } => {
			const active = grouping.activeGrouping;
			const primary = view.groupingAttribute;
			if (!active || !primary || grouping.effectiveLayout !== 'grouped') {
				return { nodes: graph.nodes };
			}
			const secondary = view.subGroupingAttribute;
			const placed = buildGroupingPlacement({
				allNodes: graph.nodes,
				activeGrouping: active,
				primaryAttribute: primary,
				subAttribute: secondary,
				expandedIds: view.expanded,
				expandedSubIds: view.expandedSub
			});
			const localizedSpec: SolverGroupingSpec = {
				...placed.spec,
				primaryRegions: placed.spec.primaryRegions.map((region) => ({
					key: region.key,
					label: localizeRegionLabel(region, primary)
				})),
				...(secondary && placed.spec.secondaryRegions
					? {
							secondaryRegions: placed.spec.secondaryRegions.map((region) => ({
								key: region.key,
								label: localizeRegionLabel(region, secondary)
							}))
						}
					: {})
			};
			return { nodes: placed.nodes, grouping: localizedSpec };
		}
	);

	const builtSolverGraph = $derived(
		buildSolverGraph({
			worksiteId,
			nodes: solverPlacement.nodes,
			links: graph.links,
			grouping: solverPlacement.grouping
		})
	);

	const solverConfig = $derived<LayoutConfig>({
		...DEFAULT_LAYOUT_CONFIG,
		grouping_keys: builtSolverGraph.groupingKeys,
		free_aspect: freeAspect ?? 1.75
	});

	const solverController = createMapSolverController({
		solver:
			typeof Worker !== 'undefined'
				? createMapSolver()
				: {
						solveGraph: () => new Promise(() => {}),
						dispose: () => {}
					},
		worksiteId: () => worksiteId,
		graphRevision: () => builtSolverGraph.graphRevision,
		graph: () => builtSolverGraph.graph,
		config: () => solverConfig,
		enabled: () =>
			typeof Worker !== 'undefined' &&
			(builtSolverGraph.groupingKeys.length > 0 || freeAspect !== undefined)
	});
	onDestroy(() => solverController.dispose());

	// The dot-size key mirrors the lab's dotScale + screenRadius at the fitted overview zoom
	// so live zoom gestures never reflow the bottom legend bar.
	const dotSizeKey = $derived(dotSizeKeyGeometry(solverController.scene, camera.framedZoom));
</script>

<svelte:window
	onkeydown={(event) => {
		if (isAppLocked()) return;
		handleEscape(event);
	}}
/>

<div class="relative flex h-full min-h-0 min-w-0 flex-1 flex-col">
	<p class="sr-only" aria-live="polite">
		<!-- The map announces both the selection and the Isolated reframe. -->
		{#if selectedWorker}
			{view.isolatedInEffect
				? m.mapping_selected_isolated({ name: selectedWorker.name })
				: m.mapping_selected({ name: selectedWorker.name })}
		{/if}
	</p>
	<!--
		Below lg the stacked panels (control strip, bottom bar, dot key) are in normal
		flow inside this canvas band. Rather than gating on viewport height (which misses
		tall phones at enlarged text because @media rem uses the browser's 16 px default),
		the drawing surface keeps a definite below-lg minimum height and this frame drops
		min-h-0 below lg so the band grows naturally into the page scroller whenever the
		stacked chrome needs room. Desktop (lg+) stays min-h-0 flex-1 with floating keys.
	-->
	<div
		data-testid="relationship-map-canvas"
		data-map-ready={mapReady ? 'true' : undefined}
		data-solver-status={solverController.status}
		data-solver-winner={solverController.winnerIndex ?? undefined}
		bind:this={canvasElement}
		class="map-frame relative flex min-w-0 flex-1 flex-col overflow-hidden {workspaceSurface} lg:min-h-0"
	>
		<MapLabCanvas
			{worksiteId}
			scene={solverController.scene}
			sceneKey={solverController.sceneKey}
			solverStatus={solverController.status}
			solverError={solverController.error}
			solverWinner={solverController.winnerIndex}
			solveCount={solverController.solveCount}
			primaryLabels={builtSolverGraph.primaryLabels}
			secondaryLabels={builtSolverGraph.secondaryLabels}
			unconnectedLabel={m.mapping_no_answer_attribute({ attribute: m.domain_relationships() })}
			nodes={graph.nodes}
			attributes={tooltipAttributes}
			formatValue={formatAttributeValue}
			{camera}
			selectedId={view.selectedId}
			hoveredId={view.hoveredId}
			{previewId}
			isolated={view.isolatedInEffect}
			{ghostedIds}
			hiddenIds={excludedIds}
			{hiddenEdgeSet}
			{highlightIds}
			{searchMatchIds}
			{stripHeight}
			keySize={{ width: keyWidth, height: keyHeight }}
			dotKeySize={{ width: dotKeyWidth, height: dotKeyHeight }}
			cardOpen={selectedWorker !== undefined}
			{emptyKind}
			isolateName={selectedWorker?.name}
			onExitIsolate={() => (view.isolated = false)}
			hiddenCount={filteredIds.size}
			{activeFilterLabels}
			onClearFilters={runClearFilters}
			onSelect={handleSelect}
			onHover={(id) => (view.hoveredId = id)}
			onFreeAspectChange={(aspect) => (freeAspect = aspect)}
			onReady={() => (mapReady = true)}
		>
			{#snippet children({ resetFrame, reveal })}
				<a
					href="#mapping-table"
					class="sr-only focus:not-sr-only focus:absolute focus:top-2 focus:left-2 focus:z-50 focus:rounded-control focus:bg-panel focus:px-3 focus:py-2 focus:text-sm focus:font-medium focus:ring-1 focus:ring-rule-strong focus:outline-none"
					data-testid="skip-to-map-table"
					onclick={(event) => {
						event.preventDefault();
						document.getElementById('mapping-table')?.focus();
					}}
				>
					{m.mapping_skip_to_table()}
				</a>
				<MapTable
					nodes={projectedVisibleNodes}
					links={visibleGraph.links}
					groupingAttribute={grouping.groupingAttribute}
					subGroupingAttribute={grouping.effectiveSubGroupingAttribute}
					reading={grouping.activeGrouping}
					{languages}
					{highlightIds}
					selectedId={view.selectedId}
					onSelect={handleSelect}
				/>
				<MapToolbar
					panZoom={camera}
					bind:query={view.query}
					matchCount={searchResultList.matchedIds.length}
					results={searchResultList.results}
					onChooseResult={(id) => chooseResult(id, reveal)}
					onOpenResultInWorkers={openResultInWorkers}
					{view}
					{savedViews}
					{attributes}
					{languages}
					{highlightCount}
					groupingReadings={grouping.groupingReadings}
					subGroupingReadings={grouping.subGroupingReadings}
					activeGroupingReading={grouping.activeGroupingReading}
					{workerNames}
					expansionBranches={grouping.primaryExpansionBranches}
					expansionRefusal={grouping.expansionRefusal}
					subExpansionBranches={grouping.secondaryExpansionBranches}
					subExpansionRefusal={grouping.subExpansionRefusal}
					onToggleExpansion={grouping.togglePrimaryExpansion}
					onToggleSubExpansion={grouping.toggleSecondaryExpansion}
					onClearGrouping={clearGrouping}
					undo={undo.current}
					onUndo={undo.apply}
					onDismissUndo={undo.dismiss}
					onPauseUndo={undo.pause}
					onResumeUndo={undo.resume}
					onReset={runReset}
					onResetFrame={resetFrame}
					hasScene={emptyKind === undefined}
					onClearFilters={runClearFilters}
					boundary={canvasElement}
					bind:stripHeight
				/>
			{/snippet}
		</MapLabCanvas>
		<SavedViewReviewDialog views={savedViews} {attributes} />
		<!-- A footer, not an overlay. As an overlay it covered the toolbar's own
	     bottom bar, so the Isolate control was unreadable and unaidable on
	     every phone while still being the hit target underneath.

	     It is a division inside the pad rather than a surface of its own: the
	     rule is the only thing between the map and the key, because two
	     surfaces here would have to differ by a stop and neither has one to
	     spare. Its counts are the label voice.

     The bar tightens vertically on phones. Height is the scarce resource
     there — the canvas is the whole point of the surface and must still
     end above the fold with the option rail reachable beneath it — while
     from the tablet rung up there is room to give the key a comfortable
     band, which is what every other bar in the app takes.

     At lg the key floats over the canvas on the bottom bar's own row, and its
     width is capped by the bar's measured controls, so the two share the row
     and cannot overlap; the key wraps to a second line instead. -->
		<div
			data-testid="mapping-bottom-bar"
			class:reserve-key-space={selectedWorker !== undefined}
			bind:offsetHeight={keyHeight}
			bind:offsetWidth={keyWidth}
			role="group"
			aria-label={m.mapping_key_group()}
			data-material={floatingChrome.current ? 'glass' : undefined}
			style:--key-room="{dotKeyWidth + floatingGutter * 3}px"
			class="map-key flex shrink-0 flex-col gap-1 border-t border-rule bg-panel px-4 py-2 md:py-3 lg:pointer-events-none lg:absolute lg:bottom-3 lg:left-3 lg:z-10 lg:max-w-[calc(100%-var(--key-room))] lg:rounded-control lg:border-0 lg:bg-transparent lg:p-0"
		>
			<!-- The scope shares the key's measured footprint. A change of
			     grouping must never put text over the drawing. -->
			<p data-testid="map-scope-reading" class="label num max-w-full self-start text-ink-3">
				{[
					view.isolatedInEffect
						? m.mapping_scope_isolated({ listed: scope.listed, total: scope.total })
						: m.mapping_scope_drawn({ drawn: scope.drawn, total: scope.total }),
					...(scope.hidden > 0 ? [m.mapping_scope_hidden({ hidden: scope.hidden })] : []),
					...(grouping.groupingAttribute
						? [m.mapping_scope_grouped({ attribute: grouping.groupingAttribute.name })]
						: [])
				].join(' · ')}
			</p>
			<!--
				Two rows are reserved (2.875rem = 2×1.3125rem row + 0.25rem gap; 46px
				at Standard density). The items sit within a pixel of the container
				width, so their sub-pixel settlement flips the row count after mount;
				that late wrap grew this legend by 25px and shrank the canvas under
				its own chart, which then clipped. A rem value keeps the reserve
				exactly two rows at every density, so the canvas size is fixed from
				the first paint.
			-->
			<ul
				class="flex min-h-[2.875rem] w-full min-w-0 flex-wrap items-center gap-x-1 gap-y-1 text-sm lg:pointer-events-auto lg:min-h-0 lg:w-auto lg:gap-x-0 lg:rounded-control lg:p-0 lg:text-[0.6875rem] xl:gap-x-1 xl:text-xs"
			>
				{#each assessmentOptions as assessment (assessment)}
					{@const shown = !view.hiddenAssessments.includes(assessment)}
					<li>
						<!-- Kept raw: the strike-through of a hidden assessment is not part of any ui control. -->
						<button
							type="button"
							aria-pressed={shown}
							aria-label={shown
								? (baseCounts[assessment] ?? 0) === 1
									? m.mapping_key_shown_one({
											assessment: assessmentLabel(assessment),
											count: baseCounts[assessment] ?? 0
										})
									: m.mapping_key_shown_other({
											assessment: assessmentLabel(assessment),
											count: baseCounts[assessment] ?? 0
										})
								: (baseCounts[assessment] ?? 0) === 1
									? m.mapping_key_hidden_one({
											assessment: assessmentLabel(assessment),
											count: baseCounts[assessment] ?? 0
										})
									: m.mapping_key_hidden_other({
											assessment: assessmentLabel(assessment),
											count: baseCounts[assessment] ?? 0
										})}
							class="flex min-h-tap items-center gap-2 rounded-control px-2 whitespace-nowrap hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus aria-[pressed=false]:text-ink-3 aria-[pressed=false]:line-through md:min-h-8 lg:gap-1 lg:px-0.5 xl:gap-1.5 xl:px-1"
							onclick={() => view.toggleAssessment(assessment)}
						>
							<span
								aria-hidden="true"
								class="assessment-mark transition-opacity"
								style={`background-color: ${assessmentColorFor(assessment)}`}
								style:opacity={shown ? 1 : 0.3}
							></span>
							{assessmentLabel(assessment)}
							<span class="label num text-ink">{baseCounts[assessment] ?? 0}</span>
						</button>
					</li>
				{/each}
			</ul>
		</div>
		<!-- The dot-size key: one line along the bottom right, its circles in the map's
		     proportions at one fixed size, so the key never changes size with the zoom.
		     Below lg it is its own row under the colour key; from lg up it floats over
		     the canvas. -->
		<div
			data-testid="mapping-dot-key"
			data-material="glass"
			class:reserve-key-space={selectedWorker !== undefined}
			bind:offsetHeight={dotKeyHeight}
			bind:offsetWidth={dotKeyWidth}
			role="img"
			aria-label={m.mapping_dot_key_aria()}
			class="flex w-full shrink-0 flex-col items-end gap-1 border-t border-rule bg-panel px-4 py-2 text-[0.6875rem] text-ink-3 lg:pointer-events-auto lg:absolute lg:right-3 lg:bottom-3 lg:z-10 lg:w-fit lg:max-w-[calc(100%-1.5rem)] lg:border-0 lg:px-2 lg:py-1"
		>
			<span class="label text-ink-3">{m.domain_relationships()}</span>
			<svg
				aria-hidden="true"
				viewBox={`0 0 ${dotSizeKey.width} ${dotSizeKey.height}`}
				width={dotSizeKey.width}
				class="h-auto max-w-[22rem] shrink-0 overflow-visible lg:min-h-8"
			>
				{#each dotSizeKey.steps as step (step.label)}
					<circle
						cx={step.x}
						cy={dotSizeKey.height / 2}
						r={step.r}
						fill="none"
						class="stroke-ink-3"
					/>
					<text
						x={step.x + step.r + 3}
						y={dotSizeKey.height / 2}
						dominant-baseline="middle"
						class="num fill-ink-3"
					>
						{step.label}
					</text>
				{/each}
			</svg>
		</div>
		{#if selectedWorker}
			<WorkerDossier
				worker={selectedWorker}
				neighbours={selectedNeighbours}
				attributes={cardAttributes}
				{languages}
				isolated={view.isolatedInEffect}
				onSelectNeighbour={handleSelect}
				onPreview={(id) => (previewId = id)}
				onIsolate={() => (view.isolated = !view.isolated)}
				onOpenInWorkers={() => (person.workersSelectedId = selectedWorker?.id ?? null)}
				onClose={() => view.select('')}
				dockTop={stripHeight}
				dockBottom={Math.max(keyHeight, dotKeyHeight) + 2 * floatingGutter}
			/>
		{/if}
	</div>
</div>

<style>
	/* A short canvas at large text sizes has room for the dossier or the keys.
	   Keep the keys measured so opening a record never recalculates the graph. */
	@media (width >= 64rem) {
		.map-frame {
			container: map-frame / size;
		}
		/* The two keys share one rule. Keep it out of the measured key
		   boxes so the drawing and the selection dock stay in place. */
		.map-key::before {
			content: '';
			position: absolute;
			top: -0.5rem;
			width: calc(100cqw - 1.5rem);
			height: 1px;
			background: var(--rule);
			pointer-events: none;
		}
		@container map-frame (height < 23rem) {
			.reserve-key-space {
				visibility: hidden;
			}
		}
	}
</style>
