<script lang="ts">
	/**
	 * The map's canvas: it asks the arrangement module where every Worker draws
	 * under the current mode, glides the dots from where they were last drawn,
	 * draws the grouping regions behind them, and renders each Worker as a dot
	 * you can read, focus and drag.
	 */
	import { Chart as LayerChart, Layer, Circle } from 'layerchart';
	import * as Chart from '#lib/components/ui/chart/index.ts';
	import { MediaQuery, SvelteMap, SvelteSet } from 'svelte/reactivity';
	import { getContext, onDestroy, untrack, type Snippet } from 'svelte';
	import { appSettingsContextKey, type AppSettingsContext } from '#lib/shared/app/app-settings.ts';
	import { createLayoutGate, expectedRootFontPx } from '../map-layout-gate.ts';
	import { reducedMotion as motionIsReduced } from '#lib/shell/motion.svelte.ts';
	import { NARROW_BREAKPOINT } from '#lib/hooks/is-mobile.svelte.ts';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Point, GroupRegion } from '../layout/graph-layout.ts';
	import {
		freeCanvasBox,
		freeCanvasInMap,
		freeCanvasInsets as readFreeCanvasInsets
	} from '../layout/graph-free-canvas.ts';
	import { noAnswerWords } from '../map-view-model.ts';
	import { smallNetworkLimit } from '../engine/types.ts';
	import { framingPadding } from '../engine/geometry.ts';
	import { createSceneEngine, sceneFrame, sceneText, type SceneInput } from '../engine/scene.ts';
	import {
		applyManual,
		noManual,
		shifted,
		translateGroupRegions,
		type ManualGeometry
	} from '../layout/graph-manual.ts';
	import { attachName, freezeName, thawName, type FrozenName } from '../map-frozen-names.ts';
	import { mapLabelText, type Box as LabelBox } from '../labels/graph-label-placement.ts';
	import {
		fontsLoadedFor,
		loadFonts,
		measureTextSnapshot,
		textFontRequests
	} from '../labels/graph-text-metrics.ts';
	import { estimateTextSnapshot, nameFontPx, type TextSnapshot } from '../engine/text.ts';
	import { boundsOf, type Rect } from '../labels/map-name-framing.ts';
	import { regionCounts } from '../map-reading.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
	import { cubicInOut, cubicOut } from 'svelte/easing';
	import { createMapCamera, isolateGlideMs, type DossierBoxes } from './map-camera.svelte.ts';
	import type { ScreenRect } from './dossier-pan.ts';
	import {
		canonicalPairKey,
		recentRelationship
	} from '#lib/shared/workers/recent-relationship.svelte.ts';
	import type { WorkerGraphNode } from '../engine/graph.ts';
	import type { MapViewModel } from '../map-view-model.ts';
	import type { PanZoom } from './map-pan-zoom.svelte.ts';
	import { interpretMapKey } from '../map-keyboard.ts';
	import {
		drawnNodeRadius,
		hitRadius,
		isEgoLink,
		linkOpacity,
		isHighlightFaded,
		nodeOpacity,
		nodeStroke,
		screenFixed,
		showsLabel
	} from '../map-style.ts';
	import {
		floatingKeyBoxes,
		keptNames,
		placeAllNames,
		restingNameBoxes as placedRestingNameBoxes,
		wholeMapViewport,
		type Camera,
		type NameScene,
		type PlacedName
	} from '../labels/map-name-placement.ts';
	import {
		flattenedRoutes,
		haloClipPathOf,
		labelViewRegions,
		layoutReservedRects,
		regionKeysOf
	} from './map-drawing.ts';
	import { createMapDrag } from './map-drag.svelte.ts';
	import { createHoverIntent } from './map-hover-intent.svelte.ts';
	import { createPublishedReport } from './map-canvas-published-report.svelte.ts';
	import MapRegionsLayer from './map-regions-layer.svelte';
	import MapNodeTooltip from './map-node-tooltip.svelte';
	import MapEmptyState from './map-empty-state.svelte';
	import type { MapEmptyKind } from '../map-scope.ts';

	const engine = createSceneEngine();

	type Props = {
		/** Active Worksite ID, used to scope transient relationship cues and first reveal. */
		worksiteId?: string;
		nodes: readonly WorkerGraphNode[];
		attributes: readonly WorkerAttributeDefinition[];
		groupingAttribute: WorkerAttributeDefinition | undefined;
		subGroupingAttribute: WorkerAttributeDefinition | undefined;
		viewModel: MapViewModel;
		colorFor: (node: WorkerGraphNode) => string;
		radiusFor: (node: WorkerGraphNode) => number;
		formatValue: (value: string | string[] | undefined) => string;
		chartConfig: Chart.ChartConfig;
		panZoom: PanZoom;
		/** The floating strip's measured height, from the toolbar. */
		stripHeight: number;
		previewId: string;
		/** The floating key's measured box (bottom-left corner), kept clear of region labels. */
		keySize?: { width: number; height: number };
		/** The dot-size key, floating over the bottom-right corner. */
		dotKeySize?: { width: number; height: number };
		/** Whether the worker card is open, so its column leaves the free canvas. */
		cardOpen: boolean;
		/** The user-set gap between group bodies. */
		groupGap: number;
		/** Which empty state to show, when nobody is drawn. */
		emptyKind: MapEmptyKind | undefined;
		/** The Isolate focus's name, for the empty-Isolate state. */
		isolateName: string | undefined;
		onExitIsolate: () => void;
		/** How many Workers the filters are hiding, for the empty state. */
		hiddenCount: number;
		/**
		 * The toolbar and the rest of the canvas frame. The reset control asks the
		 * canvas to recover the view, because the drawn geometry lives here.
		 */
		children?: Snippet<[{ resetFrame: () => void; reveal: (id: string) => void }]>;
		/** The filter groups currently hiding workers, for the empty state. */
		activeFilterLabels: readonly string[];
		onClearFilters: () => void;
		onSelect: (workerId: string) => void;
		onHover: (workerId: string) => void;
		onReady: () => void;
	};

	let {
		worksiteId = '',
		nodes,
		attributes,
		groupingAttribute,
		subGroupingAttribute,
		viewModel,
		colorFor,
		radiusFor: baseRadiusFor,
		formatValue,
		chartConfig,
		panZoom,
		stripHeight,
		previewId,
		cardOpen,
		keySize,
		dotKeySize,
		groupGap,
		emptyKind,
		isolateName,
		onExitIsolate,
		hiddenCount,
		activeFilterLabels,
		onClearFilters,
		onSelect,
		onHover,
		onReady,
		children
	}: Props = $props();

	function currentIsolateReturnKey(): string {
		return [
			worksiteId,
			viewModel.effectiveLayout,
			groupingAttribute?.id ?? '',
			subGroupingAttribute?.id ?? '',
			viewModel.layoutNodes
				.map((node) => node.id)
				.sort()
				.join(','),
			settled.revision
		].join('|');
	}

	/** Where the camera stands: framing, resize, Isolate and back, Reset, and the dossier nudge. */
	const camera = createMapCamera({
		panZoom: () => panZoom,
		reducedMotion: () => reducedMotion,
		size: () => ({ width, height }),
		freeCanvas: () => freeCanvas,
		layoutCanvas: () => layoutCanvas,
		layoutKey: () => layoutKey,
		fitKey: () => fitKey,
		returnKey: currentIsolateReturnKey,
		manualRevision: () => manualRevision,
		measured: () => firstMeasured,
		isolated: () => viewModel.isolated,
		grouped: () => groupingAttribute !== undefined,
		composed: () => hasPacket,
		composedCap: () => groupedFitCap,
		frame: () => settledFrame,
		wholeFrame: () =>
			sceneFrame({
				arrangement: settled,
				composed: scene.composed,
				grouped: groupingAttribute !== undefined,
				visibleNodes: viewModel.layoutNodes,
				radiusFor: baseRadiusFor
			}),
		dots: () =>
			viewModel.visibleNodes.flatMap((node) => {
				const point = settled.positions.get(node.id);
				return point ? [{ ...point, radius: baseRadiusFor(node) }] : [];
			}),
		landed: () => landed,
		restingNameBoxes,
		namesClipped,
		onReframe: finishReveal,
		onFramed: signalReady,
		onFirstFrame: startFirstReveal,
		selectedId: () => viewModel.selectedId,
		sceneReady: () => sceneReady,
		isolateMoving: () => isolateTransitionActive,
		docked: () => floatingChrome.current && surfaceElement !== undefined,
		dossierBoxes
	});

	/** 7.17: active transient relationship cue pair keys (pairKey -> active). */
	let activeCueKeys = $state<ReadonlySet<string>>(new Set());
	const cueTimers = new SvelteMap<string, ReturnType<typeof setTimeout>>();

	/** 12.07: single 360ms ease-out reveal of edges and decorative region fills per Worksite mount. */
	let revealOpacity = $state(1);
	let revealFrame: number | undefined;
	let revealedWorksite = '';
	let revealUserInteracted = false;

	function finishReveal() {
		if (revealFrame !== undefined) {
			cancelAnimationFrame(revealFrame);
			revealFrame = undefined;
		}
		if (revealOpacity !== 1) revealOpacity = 1;
	}

	function startFirstReveal() {
		if (
			revealUserInteracted ||
			reducedMotion ||
			revealedWorksite === (worksiteId || '__default__') ||
			viewModel.visibleNodes.length === 0
		) {
			revealedWorksite = worksiteId || '__default__';
			revealOpacity = 1;
			return;
		}
		revealedWorksite = worksiteId || '__default__';
		const start = performance.now();
		revealOpacity = 0.35;
		const step = (now: number) => {
			const progress = Math.min(1, (now - start) / MOTION_MS.reveal);
			revealOpacity = 0.35 + 0.65 * cubicOut(progress);
			revealFrame = progress < 1 ? requestAnimationFrame(step) : undefined;
		};
		revealFrame = requestAnimationFrame(step);
	}

	/** Whether any drawn name crosses the canvas edge or a floating key; undefined with no map. */
	function namesClipped(): boolean | undefined {
		const layer = panZoom.layer;
		if (!layer?.ownerSVGElement) return undefined;
		const matrix = layer.getScreenCTM();
		const viewport = nameViewport();
		if (!matrix || !viewport) return false;
		const excluded = nameChrome(panZoom);
		return [...layer.querySelectorAll('text[data-node-label]')].some((name) => {
			const screen = name.getBoundingClientRect();
			const box = {
				left: (screen.left - matrix.e) / matrix.a,
				right: (screen.right - matrix.e) / matrix.a,
				top: (screen.top - matrix.f) / matrix.d,
				bottom: (screen.bottom - matrix.f) / matrix.d
			};
			return (
				box.left < viewport.left ||
				box.right > viewport.right ||
				box.top < viewport.top ||
				box.bottom > viewport.bottom ||
				excluded.some(
					(reserved) =>
						box.left < reserved.right &&
						box.right > reserved.left &&
						box.top < reserved.bottom &&
						box.bottom > reserved.top
				)
			);
		});
	}

	/** An explicit search centres the match in the space beside its dossier.
	 * Selection alone leaves a hand-positioned camera alone. */
	function reveal(id: string) {
		const point = drawn.get(id);
		if (!point || viewModel.isolated || !sceneReady) return;
		if (!camera.goTo(point)) return;
		const ring = surfaceElement?.querySelector(
			`[data-node-id="${CSS.escape(id)}"] [data-focus-ring]`
		);
		ring?.animate(
			[{ strokeWidth: '2.5px' }, { strokeWidth: '5px', offset: 0.68 }, { strokeWidth: '2.5px' }],
			{ duration: MOTION_MS.travel, easing: 'ease-in-out' }
		);
	}

	let width = $state(720);
	let height = $state(520);

	const visibleIds = $derived(new Set(viewModel.visibleNodes.map((node) => node.id)));

	// The free canvas: the space the floating control strip, bottom bar and open
	// worker card leave the drawing (panels never reflow it). The camera reads its insets, so a
	// fit keeps the map clear of the chrome an organizer is reading. Below `lg` the
	// chrome is in-flow and covers nothing.
	const floatingChrome = new MediaQuery('min-width: 1024px');
	const surface = $derived({ width, height });
	// Grouped compositions already reserve the two key rectangles. On a Free
	// map even an unlabelled dot needs to clear the taller key. The camera's
	// framing padding covers the 12px gutter just as it does above the strip.
	const barHeight = $derived(
		groupingAttribute ? 0 : Math.max(keySize?.height ?? 0, dotKeySize?.height ?? 0)
	);
	const chrome = $derived(
		readFreeCanvasInsets({ floating: floatingChrome.current, stripHeight, barHeight, cardOpen })
	);
	const freeCanvas = $derived(freeCanvasBox(surface, chrome));

	$effect(() => {
		camera.applyInsets();
	});

	// The effects stay here, in this order; the camera reads what it needs through its host.
	$effect(() => camera.followSize());
	$effect(() => camera.follow());

	/** How many Workers every drawn region holds, keyed the way the layout keys them. */
	const counts = $derived(
		regionCounts(viewModel.visibleNodes, groupingAttribute, subGroupingAttribute)
	);

	/*
	 * The arrangement reads a layout canvas, not the live size: captured from the
	 * settled canvas when the map is laid out and again only on a re-layout
	 * (data, filter, Grouping, Sub-grouping or layout mode). A resize never
	 * re-solves; the camera refits the same arrangement instead.
	 */
	/** The first measurement is part of the first layout; later sizes are resizes. */
	let firstMeasured = $state(false);
	$effect(() => {
		if (firstMeasured || !surfaceElement || width <= 0 || height <= 0) return;
		// Floating chrome reports its height after mount; the first layout waits for it.
		if (floatingChrome.current && (stripHeight <= 0 || !keySize?.width || !dotKeySize?.width))
			return;
		let cancelled = false;
		let frame = 0;
		const gate = createLayoutGate();
		const sample = () => {
			if (cancelled || firstMeasured) return;
			const ready = gate.step({
				appearanceApplied: appearanceApplied(),
				size: surfaceElement
					? `${surfaceElement.clientWidth}x${surfaceElement.clientHeight}|${stripHeight}|${keySize?.width}x${keySize?.height}|${dotKeySize?.width}x${dotKeySize?.height}`
					: ''
			});
			if (!ready) {
				frame = requestAnimationFrame(sample);
				return;
			}
			layoutCanvas = {
				key: layoutCanvas.key,
				width,
				height,
				free: layoutFree(),
				reserved: layoutReserved()
			};
			takeText();
			firstMeasured = true;
		};
		// The first layout takes the fonts it can have, never waiting indefinitely; the chrome
		// sizes then settle under the gate before the capture.
		const { names, headings } = untrack(() => textStrings);
		const fonts =
			surfaceElement && document.fonts
				? loadFonts(document.fonts, textFontRequests(surfaceElement, names, headings), 1000)
				: Promise.resolve(false);
		void fonts.then(() => {
			if (!cancelled) frame = requestAnimationFrame(sample);
		});
		// Upgrade path: if the first layout used estimated text because fonts missed the
		// window above, re-take once they arrive so composition runs on measured widths.
		// The scene reads the snapshot, so it re-runs from the new revision.
		if (typeof document !== 'undefined' && document.fonts) {
			void document.fonts.ready.then(() => {
				if (cancelled) return;
				untrack(() => {
					if (textSnapshot?.source === 'estimate') takeText();
				});
			});
		}
		return () => {
			cancelled = true;
			cancelAnimationFrame(frame);
		};
	});

	const settingsContext = getContext<AppSettingsContext | undefined>(appSettingsContextKey);
	/**
	 * Whether the root's computed font size is the saved density's: the cached first paint can
	 * differ from it, and the stylesheet can apply a frame after the attribute.
	 */
	function appearanceApplied() {
		if (!settingsContext || typeof document === 'undefined') return true;
		const computed = getComputedStyle(document.documentElement);
		const textScale = Number(computed.getPropertyValue('--text-scale')) || 1;
		const expected = expectedRootFontPx(settingsContext.density, textScale);
		return Math.abs(parseFloat(computed.fontSize) - expected) < 0.01;
	}

	/** The floating keys, in pixels from the free canvas's top-left: text steps around them. */
	function layoutReserved() {
		return layoutReservedRects({
			floating: floatingChrome.current,
			free: layoutFree(),
			keySize,
			dotKeySize
		});
	}

	/** The free canvas as laid out: persistent chrome excluded, the worker card closed. */
	function layoutFree() {
		const box = freeCanvasBox(
			{ width, height },
			readFreeCanvasInsets({
				floating: floatingChrome.current,
				stripHeight,
				// Only the camera moves to clear the keys. Reuse the same layout
				// coordinates when a key wraps or a Worker card opens.
				barHeight: 0,
				cardOpen: false
			})
		);
		return { width: box.width, height: box.height };
	}

	/**
	 * The strings the composition reserves room for: the names that stand at rest
	 * and the group headings with their counts. Selection, hover and search are
	 * not in it.
	 */
	const sceneData = $derived({
		mode: viewModel.effectiveLayout,
		nodes: viewModel.layoutNodes,
		links: viewModel.layoutLinks,
		groupingAttribute,
		subGroupingAttribute,
		noAnswer: noAnswerWords,
		restingNameIds: viewModel.restingLabelIds
	});
	const textStrings = $derived(sceneText(sceneData));

	/** The numeric text snapshot the layout was composed with: frozen until a layout or data trigger. */
	let textSnapshot = $state.raw<TextSnapshot | undefined>(undefined);
	let textSnapshotKey = '';
	/** Measures the strings now on the map; the conservative estimate stands in until fonts are ready. */
	function takeText() {
		const { names, headings, key } = untrack(() => textStrings);
		textSnapshotKey = key;
		if (surfaceElement && typeof document !== 'undefined' && document.fonts) {
			const requests = textFontRequests(surfaceElement, names, headings);
			if (fontsLoadedFor(document.fonts, requests)) {
				textSnapshot = measureTextSnapshot(surfaceElement, names, headings);
				return;
			}
			// A face still on its way: stand on the estimate, and measure once it lands.
			void loadFonts(document.fonts, requests, 5000).then((loaded) => {
				if (loaded && textSnapshotKey === key) takeText();
			});
		}
		textSnapshot = estimateTextSnapshot(names, headings);
	}
	// A rename or a changed count is a data trigger: it takes a fresh snapshot.
	$effect(() => {
		const key = textStrings.key;
		untrack(() => {
			if (firstMeasured && key !== textSnapshotKey) takeText();
		});
	});

	/**
	 * Which map a resting snapshot belongs to. A different layout, grouping or set of
	 * visible Workers is a different map, and must start from the seed again.
	 */
	const restingKey = $derived(
		[
			viewModel.effectiveLayout,
			groupingAttribute?.id ?? '',
			viewModel.layoutNodes
				.map((node) => node.id)
				.sort()
				.join(',')
		].join('|')
	);
	/** Which layout the layout canvas belongs to: a re-layout trigger captures it afresh. */
	const layoutKey = $derived(`${restingKey}|${subGroupingAttribute?.id ?? ''}`);
	let layoutCanvas = $state({
		key: '',
		width: untrack(() => width),
		height: untrack(() => height),
		free: { width: 0, height: 0 },
		reserved: [] as { x: number; y: number; width: number; height: number }[]
	});
	$effect.pre(() => {
		const key = layoutKey;
		untrack(() => {
			if (layoutCanvas.key === key) return;
			layoutCanvas = { key, width, height, free: layoutFree(), reserved: layoutReserved() };
			if (firstMeasured) takeText();
			// The bound chrome sizes follow this layout's content a frame or two later.
			if (firstMeasured && typeof requestAnimationFrame !== 'undefined') {
				requestAnimationFrame(() =>
					requestAnimationFrame(() => {
						if (layoutCanvas.key !== key) return;
						layoutCanvas = {
							key,
							width,
							height,
							free: layoutFree(),
							reserved: layoutReserved()
						};
					})
				);
			}
		});
	});
	/**
	 * What the organizer has moved, for the layout it belongs to: pure translations over the
	 * automatic arrangement. A re-layout trigger (data, filters, Grouping, hierarchy) drops it.
	 */
	let committed = $state.raw<{ key: string; manual: ManualGeometry } | undefined>(undefined);
	/** Counts kept manual moves, so a test can wait for the one it made. */
	let manualRevision = $state(0);

	function commitManual(change: (manual: ManualGeometry) => ManualGeometry) {
		const base = committed?.key === sceneKey ? committed.manual : noManual;
		committed = { key: sceneKey, manual: change(base) };
		manualRevision += 1;
	}

	/** Space held: any press pans, over hulls and dots too. */
	let spaceHeld = $state(false);

	/** Group and Worker drags, and the clicks a drag must not turn into. */
	const drag = createMapDrag({
		isolated: () => viewModel.isolated,
		grouped: () => groupingAttribute !== undefined,
		spaceHeld: () => spaceHeld,
		settled: () => settled,
		panZoom: () => panZoom,
		commitWorker: (id, delta) =>
			commitManual((manual) => ({
				...manual,
				workerShift: shifted(manual.workerShift, id, delta)
			})),
		commitGroup: (key, delta) =>
			commitManual((manual) => ({
				...manual,
				groupShift: shifted(manual.groupShift, key, delta)
			}))
	});

	/** The manual geometry now drawn: what is kept, plus the move under the pointer. */
	const manual: ManualGeometry = $derived.by(() => {
		const kept = committed?.key === sceneKey ? committed.manual : noManual;
		const group = drag.draggedGroup;
		const worker = drag.draggedWorker;
		if (!group && !worker) return kept;
		return {
			groupShift: group ? shifted(kept.groupShift, group.key, group.delta) : kept.groupShift,
			workerShift: worker ? shifted(kept.workerShift, worker.id, worker.delta) : kept.workerShift
		};
	});

	/** The automatic drawing, before the camera and any manual move. */
	const scene = $derived(
		engine.prepare({
			...sceneData,
			gap: groupGap,
			canvas: { width: layoutCanvas.width, height: layoutCanvas.height },
			free: layoutCanvas.free,
			reserved: layoutCanvas.reserved,
			text: textSnapshot
		} satisfies SceneInput)
	);
	const automatic = $derived(scene.arrangement);
	const sceneKey = $derived(scene.revision);
	// A re-layout trigger (data, filters, Grouping, hierarchy, layout mode) starts from the
	// automatic arrangement again: coming back to an earlier layout does not restore old moves.
	$effect.pre(() => {
		const key = sceneKey;
		untrack(() => {
			if (committed && committed.key !== key) committed = undefined;
		});
	});

	/** Everything that asks for a new framing: the visible set, Isolate's focus and the layout. */
	const fitKey = $derived(
		[...visibleIds].sort().join('|') +
			(viewModel.isolated ? `#${viewModel.selectedId}` : '') +
			`@${sceneKey}|${layoutKey}|${layoutCanvas.free.width}x${layoutCanvas.free.height}|${JSON.stringify(layoutCanvas.reserved)}`
	);

	const settled = $derived(
		applyManual(automatic, manual, viewModel.layoutNodes, groupingAttribute, subGroupingAttribute)
	);

	/**
	 * Where the dots are drawn toward: always the settled arrangement, so Isolate
	 * zooms and pans the shared world rather than moving dots into a second space.
	 */
	const targetPositions = $derived(settled.positions);

	/**
	 * Each Worker's dot radius in map units, counter-scaled past whole-map zoom so
	 * dots stay proportional during Isolate and manual zoom-ins.
	 */
	const radiusFor = (node: WorkerGraphNode) =>
		drawnNodeRadius(baseRadiusFor(node), panZoom.zoom, camera.wholeMapZoom);

	/** The drawn positions, published once per frame after the easing pass. */
	let drawn = $state<Map<string, Point>>(new Map());

	/**
	 * Whether the drawn dots rest exactly on the arrangement's positions. Final
	 * paths are published for exactly those positions, so they draw only once the
	 * glide has arrived; in motion the direct ties between the dots draw.
	 */
	let landed = $state(false);
	/** Readiness waits for the settled drawing, not a placeholder of straight paths. */
	let readyPending = false;
	function signalReady() {
		if (landed) announceReady();
		else readyPending = true;
	}

	/**
	 * Reports the drawing ready once the camera has stopped travelling and the standing
	 * names have been frozen at it, so a reader that waits for readiness waits for the
	 * final names too. Bounded: a camera that never arrives stops being waited on.
	 */
	let steadyFrame: number | undefined;
	let preparationError = $state<string | undefined>();
	let notifyReady = false;
	/**
	 * Whether the first drawing has been announced. Until then the dots land on whichever
	 * arrangement is current: the first framing can arrive with a second arrangement a tick
	 * behind it (once the names are measured), and gliding there would slide the whole map
	 * in just after it appears.
	 */
	let entered = false;
	function announceReady() {
		entered = true;
		notifyReady = true;
		announceFreeze();
	}

	onDestroy(() => {
		if (steadyFrame !== undefined) cancelAnimationFrame(steadyFrame);
	});

	/**
	 * Names stand inside the dots' extent where a clear spot allows it, so a name at the edge of
	 * a Free map does not run off the canvas. Free only; Isolate has its own framing.
	 */
	const nameBounds = $derived.by((): LabelBox | undefined => {
		if (groupingAttribute !== undefined || viewModel.isolated) return undefined;
		const box = boundsOf(
			viewModel.visibleNodes.flatMap((node) => {
				const point = settled.positions.get(node.id);
				return point ? [{ left: point.x, top: point.y, right: point.x, bottom: point.y }] : [];
			})
		);
		return box && { left: box.x, top: box.y, right: box.x + box.width, bottom: box.y + box.height };
	});

	/** Floating keys in map coordinates at the camera being evaluated. */
	function nameChrome(camera: Camera): LabelBox[] {
		return floatingKeyBoxes(
			{ floating: floatingChrome.current, width, height, keySize, dotKeySize },
			camera
		);
	}

	/** Screen-fixed names must fit the current usable canvas at whole-map framing. */
	function nameViewport(): LabelBox | undefined {
		return wholeMapViewport({
			isolated: viewModel.isolated,
			camera: { zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY },
			framedZoom: panZoom.framedZoom,
			surface,
			chrome
		});
	}

	/**
	 * The side and ring each standing name chose at the anchor camera. Placement at another
	 * zoom replays these while the spot stays clear, so zooming does not rearrange names.
	 */
	const freeKept = $derived.by(() => {
		const anchor = camera.nameAnchor;
		if (!anchor || groupingAttribute !== undefined || viewModel.isolated) return undefined;
		return keptNames(nameScene, anchor);
	});

	/** The boxes of the names that stand at rest on the settled Free arrangement at a zoom. */
	function restingNameBoxes(zoom: number, frame: Rect): Rect[] {
		const frozen = frozenNames;
		// Once the names are frozen, a reset reads them by arithmetic; the placement search
		// is only for the first framing of a scene.
		if (!frozen || frozen.key !== nameSceneKey)
			return placedRestingNameBoxes(nameScene, zoom, frame);
		return viewModel.visibleNodes.flatMap((node) => {
			const kept = frozen.names.get(node.id);
			const dot = settled.positions.get(node.id);
			if (!kept || !dot) return [];
			const { box } = thawName(kept, dot, baseRadiusFor(node), zoom);
			return [
				{ x: box.left, y: box.top, width: box.right - box.left, height: box.bottom - box.top }
			];
		});
	}

	/**
	 * What the settled composition published, valid only while the dots rest on it
	 * and no Isolate fit is drawn. During a glide, a drag or Isolate the direct ties
	 * between the dots draw instead.
	 */
	const published = $derived(landed && !viewModel.isolated ? settled : undefined);
	/** Even if routing kept the original positions, use the measured headings
	 * and the matching frame. Only an exhausted solve lacks that geometry. */
	const hasPacket = $derived(scene.composed !== 'none');
	const composed = $derived(scene.composed === 'full');
	// A heading can move inwards on the last placement pass. Fitting its
	// smaller box a second time would zoom past the measured drawing and
	// discard the very placements that let it fit. A resize has its own fit.
	const groupedFitCap = $derived(
		composed && width === layoutCanvas.width && height === layoutCanvas.height
			? settled.composition?.scale
			: undefined
	);
	const routes = $derived(published?.routes);
	const packet = $derived(published?.composition);
	/** At the packet's own fit its reference names and headings are the drawing. */
	const atReference = $derived(
		packet !== undefined && Math.abs(panZoom.zoom / packet.scale - 1) < 0.02
	);

	/** Flattened final paths, for names to stand clear of: only the ties, never the leaders. */
	const routeSegments = $derived(flattenedRoutes(routes, packet?.scale));

	/** What a name placement reads from the drawing, as it is at the moment the placement runs. */
	const nameScene: NameScene = {
		get viewModel() {
			return viewModel;
		},
		get grouped() {
			return groupingAttribute !== undefined;
		},
		get composed() {
			return composed;
		},
		radiusFor: (node) => radiusFor(node),
		screenFixed,
		showsLabel: (id) => showsLabel(id, viewModel),
		get textSnapshot() {
			return textSnapshot;
		},
		get regions() {
			return regions;
		},
		get counts() {
			return counts;
		},
		get drawn() {
			return drawn;
		},
		get settledPositions() {
			return settled.positions;
		},
		get nameBounds() {
			return nameBounds;
		},
		camera: () => ({ zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY }),
		viewport: nameViewport,
		chrome: nameChrome,
		chromeAtFit: (zoom, frame) =>
			nameChrome(
				panZoom.targetFor(frame, framingPadding, undefined, zoom) ?? { zoom, panX: 0, panY: 0 }
			),
		get routeSegments() {
			return routeSegments;
		},
		get atReference() {
			return atReference;
		},
		// Below the Narrow tier the drawing is too small to hold every resting name
		// clear of the others, so a name that cannot be placed cleanly is dropped
		// rather than overprinted (the card and map table still name the Worker).
		get narrow() {
			return width > 0 && width < NARROW_BREAKPOINT;
		}
	};

	/**
	 * Which scene the standing names belong to: the automatic arrangement, the strings
	 * reserved for names, the visible set and Isolate's focus. A manual move is not in it.
	 */
	const nameSceneKey = $derived(
		[
			settled.revision,
			textStrings.key,
			[...visibleIds].sort().join(','),
			viewModel.isolated ? viewModel.selectedId : ''
		].join('|')
	);
	let frozenNames = $state.raw<
		| {
				key: string;
				fit: string;
				names: Map<string, FrozenName>;
				regions: GroupRegion[];
				groupShift: ReadonlyMap<string, Point>;
		  }
		| undefined
	>(undefined);
	let cachedWholeMapFrozen:
		| {
				key: string;
				names: Map<string, FrozenName>;
				regions: GroupRegion[];
				groupShift: ReadonlyMap<string, Point>;
		  }
		| undefined;
	/** The standing names, searched once for the scene as framed and kept. */
	function freezeNames() {
		untrack(() => {
			const placed = placeAllNames(
				nameScene,
				hasPacket ? settled.composition : undefined,
				freeKept
			);
			const standing = viewModel.isolated ? viewModel.labelIds : viewModel.restingLabelIds;
			const zoom = panZoom.zoom;
			// eslint-disable-next-line svelte/prefer-svelte-reactivity -- built whole, then published as one raw value
			const names = new Map<string, FrozenName>();
			for (const node of viewModel.visibleNodes) {
				const name = placed.get(node.id);
				const dot = drawn.get(node.id);
				if (!name || !dot || !standing.has(node.id)) continue;
				names.set(node.id, freezeName(name, dot, radiusFor(node), zoom));
			}
			const nextFrozen = {
				key: nameSceneKey,
				fit: fitKey,
				names,
				regions,
				groupShift: new Map(manual.groupShift)
			};
			frozenNames = nextFrozen;
			if (!viewModel.isolated) {
				cachedWholeMapFrozen = nextFrozen;
			}
		});
	}
	// A rename, a changed resting set or a filter after the first reading takes a fresh freeze.
	$effect(() => {
		const key = nameSceneKey;
		untrack(() => {
			if (frozenNames && frozenNames.key !== key && firstMeasured) announceFreeze();
		});
	});
	function announceFreeze() {
		if (steadyFrame !== undefined) cancelAnimationFrame(steadyFrame);
		let frames = 0;
		preparationError = undefined;
		const step = () => {
			steadyFrame = undefined;
			if (panZoom.animating || !landed || camera.fittingNames) {
				if (frames++ >= 180) {
					preparationError = 'Map preparation did not complete within 180 frames';
					return;
				}
				steadyFrame = requestAnimationFrame(step);
				return;
			}
			freezeNames();
			if (notifyReady) {
				notifyReady = false;
				onReady();
			}
		};
		steadyFrame = requestAnimationFrame(step);
	}

	/** 7.17: consume pending local relationship cues once a matching scene renders the edge. */
	$effect(() => {
		if (!worksiteId || !landed || shownLinks.length === 0) return;
		const visibleEdgeKeys = new Set(
			shownLinks.map((link) => canonicalPairKey(link.source, link.target))
		);
		const consumed = recentRelationship.consumeVisible(worksiteId, visibleEdgeKeys);
		if (consumed.length === 0) return;
		const duration = reducedMotion ? 1200 : MOTION_MS.travel;
		const next = new SvelteSet(activeCueKeys);
		for (const pairKey of consumed) {
			next.add(pairKey);
			const existing = cueTimers.get(pairKey);
			if (existing !== undefined) clearTimeout(existing);
			const timer = setTimeout(() => {
				cueTimers.delete(pairKey);
				const updated = new SvelteSet(activeCueKeys);
				updated.delete(pairKey);
				activeCueKeys = updated;
			}, duration);
			cueTimers.set(pairKey, timer);
		}
		activeCueKeys = next;
	});

	/** The selected dot, its name and what docks over the canvas, in screen pixels. */
	function dossierBoxes(id: string): DossierBoxes | undefined {
		if (!surfaceElement || !floatingChrome.current) return undefined;
		const nodeGroup = surfaceElement.querySelector<SVGGElement>(
			`[data-node-id="${CSS.escape(id)}"]`
		);
		const dotEl = nodeGroup?.querySelector<SVGCircleElement>(
			'circle:not([data-hit-for]):not([data-focus-ring]):not([data-selected-ring])'
		);
		if (!dotEl) return undefined;
		const toScreen = (r: DOMRect): ScreenRect => ({
			left: r.left,
			top: r.top,
			right: r.right,
			bottom: r.bottom
		});
		const labelEl = surfaceElement.querySelector<SVGTextElement>(
			`text[data-node-label="${CSS.escape(id)}"]`
		);
		const canvas = toScreen(surfaceElement.getBoundingClientRect());
		// Final docked dossier bounds (w-80 = 320px, right-3 = 12px), never animated intermediate bounds.
		const obstacles: ScreenRect[] = [
			{
				left: canvas.right - 12 - 320,
				top: canvas.top + stripHeight,
				right: canvas.right - 12,
				bottom: canvas.bottom - Math.max(keySize?.height ?? 0, dotKeySize?.height ?? 0) - 24
			}
		];
		if (stripHeight > 0) {
			obstacles.push({
				left: canvas.left,
				top: canvas.top,
				right: canvas.right,
				bottom: canvas.top + stripHeight
			});
		}
		for (const selector of [
			'[data-testid="mapping-bottom-bar"]',
			'[data-testid="mapping-dot-key"]'
		]) {
			const el = surfaceElement
				.closest('[data-testid="relationship-map-canvas"]')
				?.querySelector(selector);
			if (el) obstacles.push(toScreen(el.getBoundingClientRect()));
		}
		return {
			dot: toScreen(dotEl.getBoundingClientRect()),
			name: labelEl ? toScreen(labelEl.getBoundingClientRect()) : undefined,
			canvas,
			obstacles
		};
	}
	$effect(() => camera.followSelection());

	/**
	 * The drawing is complete for the scene on screen: arranged, framed, landed and its
	 * standing names frozen at that framing. A test waits for this, not for two equal samples.
	 */
	const sceneReady = $derived(
		frozenNames?.key === nameSceneKey &&
			frozenNames.fit === fitKey &&
			camera.framedKey === fitKey &&
			landed &&
			!camera.fittingNames &&
			!panZoom.animating &&
			!panZoom.isPanning &&
			!drag.draggedGroup &&
			!drag.draggedWorker &&
			!preparationError
	);

	/**
	 * Target-camera frozen names computed once when entering or leaving Isolate so
	 * newly revealed labels stay continuously anchored and fade in smoothly during the zoom.
	 */
	const isolatePreviewFrozen = $derived.by((): ReadonlyMap<string, FrozenName> | undefined => {
		if (!isolateTransitionActive || !camera.isolateTarget) return undefined;
		if (!viewModel.isolated && cachedWholeMapFrozen?.key === nameSceneKey) {
			return cachedWholeMapFrozen.names;
		}
		const targetCam = camera.isolateTarget;
		const targetWholeZoom = viewModel.isolated ? camera.wholeMapZoom : targetCam.zoom;
		const previewScene: NameScene = {
			...nameScene,
			radiusFor: (node) => drawnNodeRadius(baseRadiusFor(node), targetCam.zoom, targetWholeZoom),
			camera: () => targetCam
		};
		const placed = placeAllNames(
			previewScene,
			hasPacket ? settled.composition : undefined,
			freeKept
		);
		const standing = viewModel.isolated ? viewModel.labelIds : viewModel.restingLabelIds;
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- local result inside $derived
		const frozen = new Map<string, FrozenName>();
		for (const node of viewModel.visibleNodes) {
			const name = placed.get(node.id);
			const dot = drawn.get(node.id);
			if (!name || !dot || !standing.has(node.id)) continue;
			frozen.set(
				node.id,
				freezeName(
					name,
					dot,
					drawnNodeRadius(baseRadiusFor(node), targetCam.zoom, targetWholeZoom),
					targetCam.zoom
				)
			);
		}
		return frozen;
	});

	/**
	 * The names drawn: the frozen standing names thawed at the camera by arithmetic, and a
	 * selected or hovered name outside them attached beside its dot. During an Isolate glide,
	 * existing and fading names stay thawed live against `panZoom.zoom`, and arriving names
	 * thaw from the target scene's frozen placements so nothing vanishes or snaps.
	 */
	const labelPlacements = $derived.by(() => placeNames());
	function placeNames(): Map<string, PlacedName> {
		if (isolateTransitionActive) {
			const zoom = panZoom.zoom;
			// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a derived value's local result, never mutated afterwards
			const placed = new Map<string, PlacedName>();
			const preview = isolatePreviewFrozen;
			for (const node of shownNodes) {
				const dot = drawn.get(node.id);
				if (!dot) continue;
				const isLeaving = fadingIds.has(node.id);
				const isArriving = arrivingIds.has(node.id);
				const wantsNow =
					!isLeaving && viewModel.labelIds.has(node.id) && showsLabel(node.id, viewModel);
				const hadBefore = fadingLabelIds.has(node.id);
				if (!wantsNow && !hadBefore) continue;

				let kept: FrozenName | undefined;
				if (isLeaving || (!wantsNow && hadBefore)) {
					kept = transitionFrozenNames?.get(node.id);
				} else if (isArriving) {
					kept = preview?.get(node.id);
				} else if (hadBefore) {
					kept = transitionFrozenNames?.get(node.id) ?? preview?.get(node.id);
				} else {
					kept = preview?.get(node.id);
				}

				if (kept) {
					placed.set(node.id, thawName(kept, dot, radiusFor(node), zoom));
				} else if (
					wantsNow &&
					(node.id === viewModel.selectedId || node.id === viewModel.hoveredId)
				) {
					const size = textSnapshot?.names.get(node.id) ?? { width: 60, height: 14 };
					placed.set(node.id, attachName(dot, radiusFor(node), size, zoom));
				} else if (!wantsNow && hadBefore) {
					const size = textSnapshot?.names.get(node.id) ?? { width: 60, height: 14 };
					placed.set(node.id, attachName(dot, radiusFor(node), size, zoom));
				}
			}
			return placed;
		}
		const frozen = frozenNames;
		if (!frozen || frozen.key !== nameSceneKey) {
			return placeAllNames(nameScene, hasPacket ? settled.composition : undefined, freeKept);
		}
		const zoom = panZoom.zoom;
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a derived value's local result, never mutated afterwards
		const placed = new Map<string, PlacedName>();
		for (const node of viewModel.visibleNodes) {
			if (!viewModel.labelIds.has(node.id) || !showsLabel(node.id, viewModel)) continue;
			const dot = drawn.get(node.id);
			if (!dot) continue;
			const kept = frozen.names.get(node.id);
			if (kept) {
				placed.set(node.id, thawName(kept, dot, radiusFor(node), zoom));
			} else if (node.id === viewModel.selectedId || node.id === viewModel.hoveredId) {
				const size = textSnapshot?.names.get(node.id) ?? { width: 60, height: 14 };
				placed.set(node.id, attachName(dot, radiusFor(node), size, zoom));
			}
		}
		return placed;
	}

	/** The frame loop's tick id, so a change into static mode stops the loop. */
	let rafId: number | undefined;

	const reducedMotion = $derived(motionIsReduced());

	/** Lands the drawn dots exactly where they are drawn toward, with no further travel. */
	function landOn(target: Map<string, Point>) {
		drawn = new SvelteMap(target);
		departures = [];
		landed = true;
		if (readyPending && !camera.fittingNames) {
			readyPending = false;
			announceReady();
		}
	}

	/** The scene the dots were last drawn toward: a manual move keeps it and so never glides. */
	type MapLink = (typeof viewModel.visibleLinks)[number];
	let nodesBefore: readonly WorkerGraphNode[] = [];
	let linksBefore: readonly MapLink[] = [];
	let viewModelBefore: typeof viewModel | undefined;
	let isolateBefore = '';
	// Only paint the outgoing marks, never stale buttons or a second set of
	// layout inputs. The same landing that ends the move releases this snapshot.
	let departures = $state.raw<(Point & { id: string; radius: number; fill: string })[]>([]);
	/**
	 * The Workers and ties Isolate has just taken off the map. They stay mounted
	 * for the camera glide at their map coordinates and fade in lockstep with it.
	 */
	let fadingNodes = $state.raw<readonly WorkerGraphNode[]>([]);
	let fadingLinks = $state.raw<readonly MapLink[]>([]);
	let arrivingIds = $state.raw<ReadonlySet<string>>(new Set());
	let arrivingLinkIds = $state.raw<ReadonlySet<string>>(new Set());
	let fadingNodeOpacities = new Map<string, number>();
	let fadingLinkOpacities = new Map<string, number>();
	let fadingLabelIds = new Set<string>();
	let previousRegionKeys = new Set<string>();
	let transitionFrozenNames = $state.raw<ReadonlyMap<string, FrozenName> | undefined>(undefined);
	let isolateTransitionActive = $state(false);
	let isolateGlideStarted = false;
	/**
	 * Everyone drawn before the change, in that order. The fading ones are drawn in their old places in
	 * the list: moving a mounted element to the end of its parent restarts its styles, and with them
	 * the fade, so a dot that moved would vanish at once instead.
	 */
	let orderNodes = $state.raw<readonly WorkerGraphNode[]>([]);
	let orderLinks = $state.raw<readonly MapLink[]>([]);
	function inOrder<T extends { id: string }>(before: readonly T[], now: readonly T[]): T[] {
		const current = new Map(now.map((item) => [item.id, item]));
		const kept = new Set(before.map((item) => item.id));
		return [
			...before.map((item) => current.get(item.id) ?? item),
			...now.filter((item) => !kept.has(item.id))
		];
	}
	const fadingIds = $derived(new Set(fadingNodes.map((node) => node.id)));
	const fadingLinkIds = $derived(new Set(fadingLinks.map((link) => link.id)));
	const shownNodes = $derived(
		fadingNodes.length ? inOrder(orderNodes, viewModel.visibleNodes) : viewModel.visibleNodes
	);
	const shownLinks = $derived(
		fadingLinks.length ? inOrder(orderLinks, viewModel.visibleLinks) : viewModel.visibleLinks
	);
	let fadeTimer: ReturnType<typeof setTimeout> | undefined;
	onDestroy(() => {
		finishReveal();
		for (const timer of cueTimers.values()) clearTimeout(timer);
		cueTimers.clear();
		clearTimeout(fadeTimer);
	});
	function clearIsolateTransition() {
		clearTimeout(fadeTimer);
		fadeTimer = undefined;
		fadingNodes = [];
		fadingLinks = [];
		orderNodes = [];
		orderLinks = [];
		arrivingIds = new Set();
		arrivingLinkIds = new Set();
		fadingNodeOpacities = new Map();
		fadingLinkOpacities = new Map();
		fadingLabelIds = new Set();
		previousRegionKeys = new Set();
		transitionFrozenNames = undefined;
		isolateTransitionActive = false;
		camera.clearIsolateTarget();
		isolateGlideStarted = false;
	}
	$effect(() => {
		const active = isolateTransitionActive;
		const animating = panZoom.animating;
		const progress = panZoom.glideProgress;
		untrack(() => {
			if (!active) {
				isolateGlideStarted = false;
				return;
			}
			if (animating) {
				isolateGlideStarted = true;
				return;
			}
			if (isolateGlideStarted && progress >= 1) {
				clearIsolateTransition();
			}
		});
	});
	// Runs before the drawing updates, so the dots Isolate removes are still in it when it does.
	$effect.pre(() => {
		const vm = viewModel;
		const nodes = vm.visibleNodes;
		const links = vm.visibleLinks;
		const isolate = vm.isolated ? vm.selectedId : '';
		untrack(() => {
			if (!reducedMotion && !isolateBefore && !isolate && nodes.length < nodesBefore.length) {
				const kept = new Set(nodes.map((node) => node.id));
				departures = nodesBefore.flatMap((node) => {
					if (kept.has(node.id)) return [];
					const point = drawn.get(node.id);
					return point
						? [{ ...point, id: node.id, radius: radiusFor(node), fill: colorFor(node) }]
						: [];
				});
			}
			if (departures.length && (isolate || nodes.length > nodesBefore.length)) departures = [];
			if (isolate !== isolateBefore && !reducedMotion && nodesBefore.length > 0) {
				const now = new Set(nodes.map((node) => node.id));
				const nowLinks = new Set(links.map((link) => link.id));
				const prev = new Set(nodesBefore.map((node) => node.id));
				const prevLinks = new Set(linksBefore.map((link) => link.id));
				orderNodes = nodesBefore;
				orderLinks = linksBefore;
				fadingNodes = nodesBefore.filter((node) => !now.has(node.id));
				fadingLinks = linksBefore.filter((link) => !nowLinks.has(link.id));
				arrivingIds = new Set(nodes.filter((node) => !prev.has(node.id)).map((node) => node.id));
				arrivingLinkIds = new Set(
					links.filter((link) => !prevLinks.has(link.id)).map((link) => link.id)
				);
				const prevVm = viewModelBefore;
				fadingNodeOpacities = new Map(
					nodesBefore.map((node) => [node.id, prevVm ? nodeOpacity(node, prevVm) : 1])
				);
				fadingLinkOpacities = new Map(
					fadingLinks.map((link) => [link.id, prevVm ? linkOpacity(link, prevVm) : 0.5])
				);
				fadingLabelIds = new Set(
					nodesBefore
						.filter((node) => prevVm && prevVm.labelIds.has(node.id) && showsLabel(node.id, prevVm))
						.map((node) => node.id)
				);
				previousRegionKeys = regionKeysOf(nodes, prev, groupingAttribute, subGroupingAttribute);
				transitionFrozenNames = frozenNames?.names;
				isolateTransitionActive = true;
				camera.clearIsolateTarget();
				isolateGlideStarted = false;
				panZoom.prepareGlide();
				clearTimeout(fadeTimer);
				fadeTimer = setTimeout(clearIsolateTransition, isolateGlideMs + 250);
			}
			isolateBefore = isolate;
			nodesBefore = nodes;
			linksBefore = links;
			viewModelBefore = vm;
		});
	});
	let drawnScene = '';
	$effect(() => {
		const scene = String(settled.revision);
		const sameScene = untrack(() => scene === drawnScene && drawn.size > 0);
		drawnScene = scene;
		if (reducedMotion || sameScene || !entered) {
			// The static path, a manual move, Isolate toggles and the first drawing land on settled positions.
			landOn(targetPositions);
			if (rafId !== undefined) cancelAnimationFrame(rafId);
			rafId = undefined;
			return;
		}

		// Arrive at the same time on a fast display or after a missed frame.
		// A replacement scene starts from the last drawn frame, never from a stale target.
		const start = performance.now();
		const from = untrack(() => drawn);
		const target = targetPositions;
		if (!from.size || !target.size) {
			landOn(target);
			return;
		}
		landed = false;
		const step = (now: number) => {
			const fraction = Math.max(0, (now - start) / MOTION_MS.slow);
			if (fraction >= 1) {
				landOn(target);
				rafId = undefined;
				return;
			}
			const t = cubicInOut(fraction);
			const next = new SvelteMap<string, Point>();
			for (const [id, point] of target) {
				const origin = from.get(id) ?? point;
				next.set(id, {
					x: origin.x + (point.x - origin.x) * t,
					y: origin.y + (point.y - origin.y) * t
				});
			}
			drawn = next;
			rafId = requestAnimationFrame(step);
		};
		rafId = requestAnimationFrame(step);

		return () => {
			if (rafId !== undefined) {
				cancelAnimationFrame(rafId);
				rafId = undefined;
			}
		};
	});

	/** The resting arrangement's extent in map coordinates, which the framing travels to. */
	const settledFrame = $derived(
		sceneFrame({
			arrangement: settled,
			composed: scene.composed,
			grouped: groupingAttribute !== undefined,
			visibleNodes: viewModel.visibleNodes,
			radiusFor: baseRadiusFor
		})
	);

	/**
	 * One region per group, each holding the regions of its sub-groups.
	 *
	 * Regions wrap the drawn positions, so they follow the eased dots per frame
	 * instead of leading or trailing them.
	 */
	const regions = $derived.by(() => {
		const frozen = frozenNames;
		if (frozen?.key === nameSceneKey) {
			return translateGroupRegions(frozen.regions, frozen.groupShift, manual.groupShift);
		}
		if (isolateTransitionActive) {
			if (!viewModel.isolated && cachedWholeMapFrozen?.key === nameSceneKey) {
				return translateGroupRegions(
					cachedWholeMapFrozen.regions,
					cachedWholeMapFrozen.groupShift,
					manual.groupShift
				);
			}
			const cam =
				camera.isolateTarget ??
				untrack(() => ({ zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY }));
			const targetWholeZoom = viewModel.isolated ? camera.wholeMapZoom : cam.zoom;
			return labelViewRegions({
				arranger: engine.arrange,
				arrangement: scene.request,
				drawn,
				visibleNodes: viewModel.visibleNodes,
				radiusFor: (node) => drawnNodeRadius(baseRadiusFor(node), cam.zoom, targetWholeZoom),
				isolated: viewModel.isolated,
				ghostedIds: viewModel.ghostedIds,
				composed,
				textSnapshot,
				reference: atReference ? packet?.headings : undefined,
				camera: cam,
				free: freeCanvasInMap(surface, chrome),
				surface,
				floating: floatingChrome.current,
				keySize,
				dotKeySize
			});
		}
		return labelViewRegions({
			arranger: engine.arrange,
			arrangement: scene.request,
			drawn,
			visibleNodes: viewModel.visibleNodes,
			radiusFor,
			isolated: viewModel.isolated,
			ghostedIds: viewModel.ghostedIds,
			composed,
			textSnapshot,
			reference: atReference ? packet?.headings : undefined,
			camera: { zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY },
			free: freeCanvasInMap(surface, chrome),
			surface,
			floating: floatingChrome.current,
			keySize,
			dotKeySize
		});
	});

	const publishedReport = createPublishedReport({
		ready: () => sceneReady && atReference,
		textVersion: () => settled.composition?.textSource,
		packetConflicts: () => settled.composition?.conflicts,
		source: () => ({
			visibleNodes: viewModel.visibleNodes,
			visibleLinks: viewModel.visibleLinks,
			positions: drawn,
			routes: packet?.routes,
			radiusFor,
			placements: labelPlacements,
			regions,
			textSnapshot,
			zoom: panZoom.zoom,
			groupingAttribute,
			subGroupingAttribute
		})
	});

	// Diagnostics describe the initial automatic packet. Re-evaluating collisions here
	// would run expensive test-only work on every zoom, pan and manual move.

	const spotlightRegionKeys = $derived(
		regionKeysOf(nodes, viewModel.spotlightIds, groupingAttribute, subGroupingAttribute)
	);

	/**
	 * The regions holding a drawn Worker that a complete Highlight query selects.
	 * Empty when there is no complete query.
	 */
	const highlightRegionKeys = $derived(
		regionKeysOf(nodes, viewModel.highlightIds, groupingAttribute, subGroupingAttribute)
	);

	/** A region is full when the spotlight and, if there is one, the Highlight both keep it lit. */
	function regionOpacity(key: string): number {
		const spotlightLit = viewModel.spotlightIds.size === 0 || spotlightRegionKeys.has(key);
		const base =
			viewModel.highlightIds === undefined
				? spotlightLit
					? 1
					: 0.5
				: spotlightLit && highlightRegionKeys.has(key)
					? 1
					: 0.5;
		if (isolateTransitionActive && !viewModel.isolated && !previousRegionKeys.has(key)) {
			return base * panZoom.glideProgress;
		}
		return base;
	}

	function shownNodeOpacity(node: WorkerGraphNode): number {
		if (!isolateTransitionActive) {
			return fadingIds.has(node.id) ? 0 : nodeOpacity(node, viewModel);
		}
		if (fadingIds.has(node.id)) {
			return (fadingNodeOpacities.get(node.id) ?? 1) * (1 - panZoom.glideProgress);
		}
		if (arrivingIds.has(node.id)) {
			return nodeOpacity(node, viewModel) * panZoom.glideProgress;
		}
		return nodeOpacity(node, viewModel);
	}

	function shownLinkOpacity(link: MapLink): number {
		if (!isolateTransitionActive) {
			return fadingLinkIds.has(link.id) ? 0 : linkOpacity(link, viewModel);
		}
		if (fadingLinkIds.has(link.id)) {
			return (fadingLinkOpacities.get(link.id) ?? 0.5) * (1 - panZoom.glideProgress);
		}
		if (arrivingLinkIds.has(link.id)) {
			return linkOpacity(link, viewModel) * panZoom.glideProgress;
		}
		return linkOpacity(link, viewModel);
	}

	function shownLabelOpacity(node: WorkerGraphNode): number {
		if (!isolateTransitionActive) {
			return nodeOpacity(node, viewModel);
		}
		if (fadingIds.has(node.id)) {
			return (fadingNodeOpacities.get(node.id) ?? 1) * (1 - panZoom.glideProgress);
		}
		if (arrivingIds.has(node.id)) {
			return nodeOpacity(node, viewModel) * panZoom.glideProgress;
		}
		const wantsNow = viewModel.labelIds.has(node.id) && showsLabel(node.id, viewModel);
		const hadBefore = fadingLabelIds.has(node.id);
		if (wantsNow && hadBefore) return nodeOpacity(node, viewModel);
		if (wantsNow) return nodeOpacity(node, viewModel) * panZoom.glideProgress;
		return (fadingNodeOpacities.get(node.id) ?? 1) * (1 - panZoom.glideProgress);
	}

	/**
	 * The interaction surface itself, focused by keyboard readers and by the
	 * focus fallback below.
	 */
	let surfaceElement = $state<HTMLDivElement>();
	const hover = createHoverIntent({
		isPanning: () => panZoom.isPanning,
		selectedId: () => viewModel.selectedId,
		onHover: (workerId) => onHover(workerId)
	});

	onDestroy(hover.cancel);

	/** Whether the focus now sitting on the map sits on a Worker's node. */
	let focusOnNode = false;

	const haloClipId = $props.id();
	// Clip every halo around every painted dot, including its own. SVG clipping
	// affects hit testing, so a real pointer always reaches the painted dot's button.
	const haloClipPath = $derived(
		haloClipPathOf(
			viewModel.visibleNodes.map((node) => ({
				...(drawn.get(node.id) ?? { x: 0, y: 0 }),
				radius: radiusFor(node),
				hit: hitRadius(radiusFor(node), panZoom.zoom)
			}))
		)
	);

	/** Selecting a Worker by pointer: a drag that moved the dot is not a selection. */
	function selectNode(event: MouseEvent, node: WorkerGraphNode) {
		event.stopPropagation();
		if (drag.suppressesNodeClick()) return;
		onSelect(node.id);
	}

	/** The map's own keys while a Worker has focus: Enter or Space reads it, Escape clears. */
	function keyNode(event: KeyboardEvent, node: WorkerGraphNode) {
		if (event.key === 'Enter' || event.key === ' ') {
			event.preventDefault();
			onSelect(node.id);
		} else if (event.key === 'Escape') {
			// Clearing may take this very node off the map — leaving isolation
			// reframes everything — so focus follows the node only if it is still
			// drawn.
			const element = event.currentTarget;
			onSelect('');
			requestAnimationFrame(() => {
				if (focusOnNode && !(element instanceof Element && document.contains(element))) {
					focusOnNode = false;
					surfaceElement?.focus();
				}
			});
		}
	}

	/**
	 * What the surface does with a key. Only the map's own keys are handled —
	 * everything else keeps its default — and a key from a text control is
	 * never the map's: the toolbar's search field stands beside the surface,
	 * not inside it, and the guard holds even so.
	 */
	function isTextControl(target: EventTarget | null): boolean {
		if (!(target instanceof HTMLElement)) return false;
		const tag = target.tagName;
		return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable;
	}

	function handleSurfaceKey(event: KeyboardEvent) {
		if (isTextControl(event.target)) return;

		const action = interpretMapKey(event.key, event.shiftKey);
		if (!action) return;

		event.preventDefault();
		if (action.type === 'pan') panZoom.panBy(action.dx, action.dy);
		else if (action.type === 'zoom') {
			if (action.direction === 'in') panZoom.zoomIn();
			else panZoom.zoomOut();
		} else onSelect('');
	}

	/**
	 * Where focus goes when the visible set takes the focused node with it: a
	 * removed element drops focus to the body, so the map hands its surface
	 * the focus instead of leaving the keyboard reader nowhere. It runs only
	 * on a visible-set change, never on an ordinary tab or click away.
	 */
	$effect(() => {
		void visibleIds;
		if (focusOnNode && document.activeElement === document.body) {
			focusOnNode = false;
			surfaceElement?.focus();
		}
	});
</script>

<svelte:window
	onpointermove={drag.move}
	onpointerup={drag.end}
	onpointercancel={drag.end}
	onkeydown={(event) => {
		if (event.code === 'Space' && !isTextControl(event.target)) spaceHeld = true;
	}}
	onkeyup={(event) => {
		if (event.code === 'Space') spaceHeld = false;
	}}
	onblur={() => (spaceHeld = false)}
/>

<div
	class="@container relative flex min-h-0 w-full flex-1 flex-col overflow-hidden"
	onfocusin={(event) => {
		focusOnNode = event.target !== surfaceElement;
	}}
>
	{@render children?.({ resetFrame: camera.reset, reveal })}

	<!-- eslint-disable-next-line svelte/no-unused-svelte-ignore -- the compiler's a11y warnings below are suppressed for a deliberate keyboard target; the accessible name is the aria-label. -->
	<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
	<div
		bind:this={surfaceElement}
		data-testid="relationship-map-surface"
		data-map-settled={landed && !camera.fittingNames ? 'true' : undefined}
		data-scene-revision={settled.revision}
		data-layout-solves={automatic && engine.solves}
		data-camera-revision={panZoom.revision}
		data-camera-idle={panZoom.animating ? undefined : 'true'}
		data-scene-error={preparationError}
		data-manual-revision={manualRevision}
		data-manual-moves={manual.groupShift.size + manual.workerShift.size}
		data-names-frozen={frozenNames?.key === nameSceneKey ? 'true' : undefined}
		data-scene-ready={sceneReady ? 'true' : undefined}
		data-composition-chosen={settled.composition?.chosen}
		data-composition-text={settled.composition?.textSource}
		data-text-source={textSnapshot?.source}
		data-composition-published={publishedReport.published ? 'true' : undefined}
		data-layout-canvas={`${Math.round(layoutCanvas.width)}x${Math.round(layoutCanvas.height)}`}
		data-composition-scale={settled.composition?.scale}
		data-composition-report={settled.composition
			? JSON.stringify({
					chosen: settled.composition.chosen,
					work: settled.composition.work,
					conflicts: publishedReport.conflicts,
					candidates: settled.composition.candidates.map(
						({ key, status, reason, conflicts, crossings, scale, unresolved }) => ({
							key,
							status,
							reason,
							conflicts,
							crossings,
							scale,
							unresolved
						})
					)
				})
			: undefined}
		data-at-reference={atReference ? 'true' : undefined}
		data-routes-published={routes ? 'true' : undefined}
		bind:clientWidth={width}
		bind:clientHeight={height}
		tabindex="0"
		role="application"
		aria-label={m.mapping_map_aria()}
		class="order-2 min-h-0 w-full flex-1 touch-none overflow-hidden select-none"
		class:cursor-grab={!panZoom.isPanning}
		class:cursor-grabbing={panZoom.isPanning || drag.draggedGroup !== undefined}
		onwheel={(event) => {
			revealUserInteracted = true;
			finishReveal();
			panZoom.handleWheel(event);
		}}
		onpointerdown={(event) => {
			revealUserInteracted = true;
			finishReveal();
			drag.pressSurface(event);
			panZoom.startPan(event);
		}}
		onpointermove={panZoom.movePan}
		onpointerup={panZoom.endPan}
		onpointercancel={(event) => {
			drag.cancelSurfacePress();
			panZoom.endPan(event);
		}}
		onlostpointercapture={panZoom.endCapture}
		onclick={(event) => {
			focusOnNode = false;
			if (drag.dismissesOnClick(event)) onSelect('');
		}}
		onkeydown={handleSurfaceKey}
	>
		<!-- The map comes in as one motion: the whole drawing fades up once it is framed, instead of
		     cutting in. Opacity on this wrapper runs on the compositor. -->
		<Chart.ChartContainer
			config={chartConfig}
			class={`aspect-auto h-full w-full ${
				camera.framedKey === ''
					? 'opacity-0'
					: reducedMotion
						? ''
						: 'opacity-100 transition-opacity duration-(--motion-base) ease-(--ease-out)'
			}`}
		>
			<LayerChart width={Math.max(1, width)} height={Math.max(1, height)}>
				{#snippet children({ context })}
					<Layer center>
						<g
							bind:this={panZoom.layer}
							class:instant={reducedMotion}
							data-testid="relationship-map-layer"
							transform={`translate(${panZoom.panX} ${panZoom.panY}) scale(${panZoom.zoom})`}
							style:visibility={camera.framedKey === '' ? 'hidden' : undefined}
						>
							<g style:opacity={revealOpacity}>
								<MapRegionsLayer
									{regions}
									{counts}
									{regionOpacity}
									zoom={panZoom.zoom}
									grabbable={!viewModel.isolated && !spaceHeld}
									grabbing={drag.draggedGroup !== undefined}
									onGroupPress={drag.startGroup}
								/>
							</g>

							{#if departures.length}
								{#key departures}
									<g aria-hidden="true" pointer-events="none" class="departing">
										{#each departures as dot (dot.id)}
											<circle cx={dot.x} cy={dot.y} r={dot.radius} fill={dot.fill} />
										{/each}
									</g>
								{/key}
							{/if}

							{#each shownLinks as link (link.id)}
								{@const sourceId = link.source}
								{@const targetId = link.target}
								{@const dragging =
									drag.draggedWorker?.id === sourceId || drag.draggedWorker?.id === targetId}
								{@const previewing =
									previewId &&
									(sourceId === previewId || targetId === previewId) &&
									isEgoLink(link, viewModel)}
								{@const sourcePoint = drawn.get(sourceId) ?? { x: 0, y: 0 }}
								{@const targetPoint = drawn.get(targetId) ?? { x: 0, y: 0 }}
								{@const isCross = !viewModel.isolated && settled.crossLinkIds.has(link.id)}
								{@const isCued = activeCueKeys.has(canonicalPairKey(sourceId, targetId))}
								{@const path =
									routes?.get(link.id)?.d ??
									`M ${sourcePoint.x} ${sourcePoint.y} L ${targetPoint.x} ${targetPoint.y}`}
								<!-- A tie that crosses between groups is drawn heavier, so the
								     bridges between groups stand out from the ties inside them. -->
								<path
									d={path}
									class={dragging || isEgoLink(link, viewModel) || isCued
										? 'stroke-ink'
										: 'stroke-ink-3'}
									fill="none"
									stroke-width={(previewing || dragging
										? 2.5
										: isCross
											? 2
											: !groupingAttribute && viewModel.layoutNodes.length <= smallNetworkLimit
												? 1.5
												: 1) + (isCued ? 1.5 : 0)}
									style:stroke-opacity={isCued
										? 1
										: (dragging ? 0.9 : shownLinkOpacity(link)) * revealOpacity}
									style:transition={reducedMotion || isolateTransitionActive
										? 'none'
										: isCued
											? 'stroke-opacity var(--motion-travel) var(--ease-out), stroke-width var(--motion-travel) var(--ease-out)'
											: 'stroke-opacity var(--motion-base) var(--ease-out), stroke-width var(--motion-fast) var(--ease-out), opacity var(--motion-slow) var(--ease-out)'}
									vector-effect="non-scaling-stroke"
									data-tie={isCross ? 'cross' : 'within'}
									data-tie-id={link.id}
									data-tie-source={sourceId}
									data-tie-target={targetId}
									data-tie-cued={isCued ? 'true' : undefined}
									pointer-events="none"
								/>
							{/each}

							<!-- One button owns the halo and dot. The shared clip leaves every
                                 painted dot reachable above overlapping halos. -->
							<defs>
								<clipPath id={haloClipId} clipPathUnits="userSpaceOnUse">
									<path d={haloClipPath} clip-rule="evenodd" />
								</clipPath>
							</defs>

							{#each shownNodes as node (node.id)}
								{@const point = drawn.get(node.id) ?? { x: 0, y: 0 }}
								{@const radius = radiusFor(node)}
								{@const labelPlacement = labelPlacements.get(node.id)}
								{@const isActive =
									viewModel.selectedId === node.id ||
									viewModel.hoveredId === node.id ||
									drag.draggedWorker?.id === node.id ||
									previewId === node.id}
								<g>
									<g
										class={[
											'outline-none focus-visible:[&>circle[data-focus-ring]]:stroke-ring',
											!isolateTransitionActive &&
												'transition-opacity duration-(--motion-fast) ease-(--ease-out)'
										]}
										style:opacity={shownNodeOpacity(node)}
										pointer-events={fadingIds.has(node.id) ? 'none' : undefined}
										aria-hidden={fadingIds.has(node.id) ? 'true' : undefined}
										role="button"
										tabindex={fadingIds.has(node.id) ? -1 : 0}
										data-node-id={node.id}
										data-faded={isHighlightFaded(node.id, viewModel) ? 'true' : undefined}
										aria-pressed={viewModel.selectedId === node.id}
										aria-label={node.relationshipCount === 1
											? m.mapping_node_one({
													name: node.name,
													assessment: assessmentLabel(node.assessment),
													count: node.relationshipCount
												})
											: m.mapping_node_other({
													name: node.name,
													assessment: assessmentLabel(node.assessment),
													count: node.relationshipCount
												})}
										onclick={(event) => selectNode(event, node)}
										onkeydown={(event) => keyNode(event, node)}
										onpointerenter={() => hover.enter(node)}
										onpointerleave={() => hover.leave(context.tooltip)}
										onpointermove={(event) => hover.move(event, node, context.tooltip)}
										onpointerup={(event) => hover.up(event, node, context.tooltip)}
										onpointerdown={(event) => {
											// Pressing a Worker puts the card away and arms the drag.
											hover.press(context.tooltip);
											drag.startWorker(event, node.id);
										}}
									>
										<circle
											cx={point.x}
											cy={point.y}
											r={hitRadius(radius, panZoom.zoom)}
											fill="transparent"
											pointer-events={fadingIds.has(node.id) ? 'none' : 'all'}
											data-hit-for={node.id}
											clip-path={`url(#${haloClipId})`}
										/>
										<!-- The focus ring leaves a gap between the mark and the boundary,
										     so a low-degree dot still shows where focus is. -->
										<circle
											cx={point.x}
											cy={point.y}
											r={radius + screenFixed(6, panZoom.zoom)}
											class="fill-none stroke-transparent transition-colors duration-(--motion-fast) ease-(--ease-out)"
											class:stroke-ring={isActive}
											data-focus-ring
											pointer-events="none"
											stroke-width={drag.draggedWorker?.id === node.id ? 3.5 : 2.5}
											vector-effect="non-scaling-stroke"
										/>
										<Circle
											cx={point.x}
											cy={point.y}
											r={radius}
											fill={colorFor(node)}
											class="stroke-2 transition-colors duration-(--motion-fast) ease-(--ease-out)"
											stroke={nodeStroke(node, colorFor)}
										/>
										{#if viewModel.selectedId === node.id}
											<circle
												cx={point.x}
												cy={point.y}
												r={radius + screenFixed(3, panZoom.zoom)}
												fill="none"
												class="stroke-ink"
												stroke-width="2"
												vector-effect="non-scaling-stroke"
												pointer-events="none"
												data-selected-ring={node.id}
											/>
										{/if}
									</g>
									{#if labelPlacement?.leader}
										<!-- A short leader tells a displaced name its dot; it is thinner, dotted and
										     round-capped, so it never reads as a Relationship. -->
										<line
											x1={labelPlacement.leader.x1}
											y1={labelPlacement.leader.y1}
											x2={labelPlacement.leader.x2}
											y2={labelPlacement.leader.y2}
											class="stroke-ink-3"
											stroke-width="1"
											stroke-dasharray="1 2.5"
											stroke-linecap="round"
											vector-effect="non-scaling-stroke"
											style:opacity={shownLabelOpacity(node)}
											pointer-events="none"
											aria-hidden="true"
											data-name-leader={node.id}
										/>
									{/if}
									{#if labelPlacement}
										<!-- Keep the glyphs in screen pixels. Scaling the text around its anchor
										     avoids reshaping it (and stale browser metrics) on every zoom. -->
										<text
											transform={`translate(${labelPlacement.x} ${labelPlacement.y}) scale(${1 / panZoom.zoom})`}
											text-anchor={labelPlacement.textAnchor}
											dominant-baseline="central"
											aria-hidden="true"
											data-node-label={node.id}
											data-name-metrics={textSnapshot?.names.has(node.id)
												? `${textSnapshot.names.get(node.id)?.width}x${textSnapshot.names.get(node.id)?.height}`
												: undefined}
											class={[
												'pointer-events-none fill-ink font-medium',
												!isolateTransitionActive &&
													'transition-opacity duration-(--motion-fast) ease-(--ease-out)'
											]}
											style:opacity={shownLabelOpacity(node)}
											font-size={nameFontPx}
											paint-order="stroke"
											stroke="var(--panel)"
											stroke-width="3"
										>
											<title>{node.name}</title>
											{mapLabelText(node.name)}
										</text>
									{/if}
								</g>
							{/each}
						</g>
					</Layer>

					<MapNodeTooltip {attributes} {formatValue} />
				{/snippet}
			</LayerChart>
		</Chart.ChartContainer>
	</div>

	{#if emptyKind}
		<MapEmptyState
			kind={emptyKind}
			{hiddenCount}
			{activeFilterLabels}
			{isolateName}
			{onClearFilters}
			{onExitIsolate}
		/>
	{/if}
</div>

<style>
	/* Even the global 0.01ms reduced-motion duration starts a transition on
	   otherwise static SVG transforms. Apply the camera and its marks together. */
	.instant,
	.instant :global(*) {
		transition-property: none;
	}

	.departing {
		animation: withdraw var(--motion-fast) var(--ease-out) both;
	}
	@keyframes withdraw {
		to {
			opacity: 0;
		}
	}
	@starting-style {
		path[data-tie-id] {
			opacity: 0;
		}
	}
</style>
