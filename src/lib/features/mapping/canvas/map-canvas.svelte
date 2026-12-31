<script lang="ts">
	import { assessmentTokens } from '#lib/shared/workers/assessment.ts';
	/**
	 * Canvas 2D lab-parity map surface for Wobble.
	 * Drives ArchivalMapRenderer with LabCamera, manages drawable insets,
	 * theme-synced assessment colours, isolate framing, pointer/wheel/keyboard
	 * gestures, an accessible DOM overlay, hover tooltips, and empty states.
	 */
	import { onDestroy, untrack, type Snippet } from 'svelte';
	import { MediaQuery, SvelteMap, SvelteSet } from 'svelte/reactivity';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import { assessmentColorFor } from '#lib/shared/workers/assessment.ts';
	import {
		canonicalPairKey,
		recentRelationship
	} from '#lib/shared/workers/recent-relationship.svelte.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
	import { reducedMotion as motionIsReduced } from '#lib/shell/motion.svelte.ts';
	import type { WorkerGraphNode } from '../engine/graph.ts';
	import { answerDisplay } from '../engine/graph.ts';
	import { interpretMapKey } from '../map-keyboard.ts';
	import type { MapEmptyKind } from '../map-scope.ts';
	import { ArchivalMapRenderer } from '../renderer/archival-canvas.ts';
	import { edgeKey } from '../renderer/geometry.ts';
	import { getAssessmentColor } from '../renderer/palette.ts';
	import type {
		MapInsets,
		MapRenderState,
		RenderedLabels,
		ThemeMode,
		ViewportSize
	} from '../renderer/types.ts';
	import type { Assessment, CameraState, LayoutScene, PositionedNode } from '../solver/types.ts';
	import MapAccessibleOverlay from './map-accessible-overlay.svelte';
	import MapEmptyState from './map-empty-state.svelte';
	import { computeFreeAspect, type LabCamera, type MapBounds } from './map-camera.svelte.ts';

	const ISOLATE_BOUNDS_PAD = 56;
	const FREE_ASPECT_DEBOUNCE_MS = 240;
	const SETTLE_DELAY_MS = 90;
	const TOOLTIP_OFFSET = 14;
	const TOOLTIP_MARGIN = 12;
	const TOOLTIP_MAX_WIDTH = 320;

	const ASSESSMENT_KEYS = Object.keys(assessmentTokens) as Assessment[];

	type Props = {
		worksiteId: string;
		scene: LayoutScene | undefined;
		sceneKey: string;
		solverStatus: 'idle' | 'solving' | 'ready' | 'error';
		solverError: string | undefined;
		solverWinner: number | undefined;
		solveCount?: number;
		primaryLabels: ReadonlyMap<string, string>;
		secondaryLabels: ReadonlyMap<string, string>;
		unconnectedLabel: string;
		nodes: readonly WorkerGraphNode[];
		attributes: readonly WorkerAttributeDefinition[];
		formatValue: (value: string | string[] | undefined) => string;
		camera: LabCamera;
		selectedId: string;
		hoveredId: string;
		previewId: string;
		isolated: boolean;
		ghostedIds: ReadonlySet<string>;
		hiddenIds: ReadonlySet<string>;
		hiddenEdgeSet: ReadonlySet<string>;
		highlightIds: ReadonlySet<string> | undefined;
		searchMatchIds: ReadonlySet<string> | undefined;
		stripHeight: number;
		keySize?: { width: number; height: number };
		dotKeySize?: { width: number; height: number };
		cardOpen: boolean;
		emptyKind: MapEmptyKind | undefined;
		isolateName: string | undefined;
		onExitIsolate: () => void;
		hiddenCount: number;
		activeFilterLabels: readonly string[];
		onClearFilters: () => void;
		onSelect: (workerId: string) => void;
		onHover: (workerId: string) => void;
		onFreeAspectChange: (aspect: number) => void;
		onReady: () => void;
		children?: Snippet<[{ resetFrame: () => void; reveal: (id: string) => void }]>;
	};

	let {
		worksiteId,
		scene,
		sceneKey,
		solverStatus,
		solverError,
		solverWinner,
		solveCount = 0,
		primaryLabels,
		secondaryLabels,
		unconnectedLabel,
		nodes,
		attributes,
		formatValue,
		camera,
		selectedId,
		hoveredId,
		previewId,
		isolated,
		ghostedIds,
		hiddenIds,
		hiddenEdgeSet,
		highlightIds,
		searchMatchIds,
		stripHeight,
		keySize,
		dotKeySize,
		cardOpen,
		emptyKind,
		isolateName,
		onExitIsolate,
		hiddenCount,
		activeFilterLabels,
		onClearFilters,
		onSelect,
		onHover,
		onFreeAspectChange,
		onReady,
		children
	}: Props = $props();

	const renderer = new ArchivalMapRenderer();
	const floatingChrome = new MediaQuery('min-width: 1024px');
	const reducedMotion = $derived(motionIsReduced());

	let surfaceElement = $state<HTMLDivElement>();
	let canvasElement = $state<HTMLCanvasElement>();
	let viewport = $state<ViewportSize>({ cssWidth: 0, cssHeight: 0, dpr: 1 });
	let focusedId = $state('');
	let isSettling = $state(false);
	let paintedCamera = $state.raw<CameraState>();
	const cameraIdle = $derived(
		!camera.isPanning && !camera.animating && !isSettling && paintedCamera === camera.camera
	);
	let sceneReady = $state(false);
	let theme = $state<ThemeMode>('light');
	let renderedLabels = $state<RenderedLabels>({ workers: [], hulls: [] });
	const activeCueKeys = new SvelteSet<string>();
	const cueTimers = new SvelteMap<string, ReturnType<typeof setTimeout>>();

	let rafHandle: number | undefined;
	let settleTimer: ReturnType<typeof setTimeout> | undefined;
	let aspectTimer: ReturnType<typeof setTimeout> | undefined;
	let didReportInitialAspect = false;
	let lastReportedAspect: number | undefined;
	let lastAspectWindowSize: { width: number; height: number } | undefined;
	let didNotifyReady = false;
	let lastAppliedInsets: MapInsets | undefined;

	let hasSceneLoaded = false;
	let lastSceneRef: LayoutScene | undefined;
	let lastWorksiteId = '';
	let lastModeKey = '';
	let wasIsolated = false;
	let pendingFit = false;
	let focusOnNode = false;

	const insets = $derived.by((): MapInsets => {
		if (!floatingChrome.current) {
			return { top: 0, bottom: 0, left: 0, right: 0 };
		}
		const maxKeyHeight = Math.max(keySize?.height ?? 0, dotKeySize?.height ?? 0);
		return {
			top: stripHeight > 0 ? stripHeight + 12 : 0,
			bottom: maxKeyHeight > 0 ? maxKeyHeight + 20 : 0,
			left: 0,
			right: 0
		};
	});

	const revealInsets = $derived<MapInsets>({
		...insets,
		right: floatingChrome.current && cardOpen ? 360 : 0
	});

	function computeActiveBounds(
		currentScene: LayoutScene | undefined,
		isIsolated: boolean,
		hidden: ReadonlySet<string>
	): MapBounds | undefined {
		if (!currentScene) return undefined;
		if (!isIsolated) return currentScene.bounds;

		let minX = Number.POSITIVE_INFINITY;
		let minY = Number.POSITIVE_INFINITY;
		let maxX = Number.NEGATIVE_INFINITY;
		let maxY = Number.NEGATIVE_INFINITY;
		let found = false;

		for (const node of currentScene.nodes) {
			if (hidden.has(node.id)) continue;
			if (node.x < minX) minX = node.x;
			if (node.y < minY) minY = node.y;
			if (node.x > maxX) maxX = node.x;
			if (node.y > maxY) maxY = node.y;
			found = true;
		}

		if (!found) return currentScene.bounds;
		return [
			minX - ISOLATE_BOUNDS_PAD,
			minY - ISOLATE_BOUNDS_PAD,
			maxX + ISOLATE_BOUNDS_PAD,
			maxY + ISOLATE_BOUNDS_PAD
		];
	}

	const activeBounds = $derived(computeActiveBounds(scene, isolated, hiddenIds));

	const isolateReturnKey = $derived(
		[worksiteId, scene?.config.grouping_keys.join(',') ?? '', sceneKey].join('|')
	);

	const workerById = $derived(new Map(nodes.map((node) => [node.id, node])));

	const positionedById = $derived(new Map((scene?.nodes ?? []).map((node) => [node.id, node])));

	function readDocumentTheme(): ThemeMode {
		if (typeof document === 'undefined') return 'light';
		return document.documentElement.classList.contains('dark') ? 'dark' : 'light';
	}

	function resolveAssessmentPalette(themeMode: ThemeMode): Record<Assessment, string> {
		const computed =
			typeof document !== 'undefined' && typeof getComputedStyle === 'function'
				? getComputedStyle(document.documentElement)
				: undefined;
		const palette = {} as Record<Assessment, string>;
		for (const key of ASSESSMENT_KEYS) {
			const tokenValue = computed?.getPropertyValue(assessmentTokens[key]).trim();
			palette[key] = tokenValue || getAssessmentColor(key, themeMode);
		}
		return palette;
	}

	const tooltipUid = $props.id();
	const tooltipId = `${tooltipUid}-node-tooltip`;
	let tooltipHeight = $state(160);
	let tokenVersion = $state(0);

	const colorForAssessment = $derived.by((): ((assessment: Assessment) => string) => {
		void tokenVersion;
		const palette = resolveAssessmentPalette(theme);
		return (assessment: Assessment) => palette[assessment] ?? getAssessmentColor(assessment, theme);
	});

	const activeHoveredId = $derived(previewId || hoveredId || null);
	const activeTooltipId = $derived(activeHoveredId || focusedId || null);

	const cuedEdgeKeys = $derived.by((): ReadonlySet<string> | undefined => {
		if (activeCueKeys.size === 0) return undefined;
		return new Set(
			[...activeCueKeys].flatMap((pairKey) => {
				const [a, b] = pairKey.split('\u0000');
				return a && b ? [edgeKey(a, b)] : [];
			})
		);
	});

	const renderState = $derived<MapRenderState>({
		theme,
		hoveredNodeId: activeHoveredId,
		selectedNodeId: selectedId || null,
		isolatedNodeId: isolated && selectedId ? selectedId : null,
		ghostedNodeIds: ghostedIds,
		hiddenNodeIds: hiddenIds,
		hiddenEdgeSet,
		cuedEdgeKeys,
		highlightedNodeIds: highlightIds ?? null,
		searchMatchIds: searchMatchIds ?? null,
		focusedNodeId: focusedId || null,
		primaryLabels,
		secondaryLabels,
		unconnectedLabel,
		colorForAssessment,
		insets
	});

	const fadedIds = $derived.by((): ReadonlySet<string> => {
		if (isolated) return ghostedIds;
		if (!scene) return ghostedIds;
		if (searchMatchIds) {
			return new Set(
				scene.nodes
					.filter((node) => !hiddenIds.has(node.id) && !searchMatchIds.has(node.id))
					.map((node) => node.id)
			);
		}
		if (highlightIds) {
			return new Set(
				scene.nodes
					.filter((node) => !hiddenIds.has(node.id) && !highlightIds.has(node.id))
					.map((node) => node.id)
			);
		}
		return ghostedIds;
	});

	const hoveredPositioned = $derived.by((): PositionedNode | undefined => {
		if (!activeTooltipId || emptyKind !== undefined) return undefined;
		if (hiddenIds.has(activeTooltipId) || activeTooltipId === selectedId) return undefined;
		return positionedById.get(activeTooltipId);
	});

	const tooltipWorker = $derived(
		hoveredPositioned ? workerById.get(hoveredPositioned.id) : undefined
	);

	const tooltipPosition = $derived.by((): { left: number; top: number } | undefined => {
		if (!hoveredPositioned || !tooltipWorker || camera.isPanning || viewport.cssWidth <= 1) {
			return undefined;
		}
		const [sx, sy] = renderer.worldToScreen(
			hoveredPositioned.x,
			hoveredPositioned.y,
			viewport,
			camera.camera
		);
		const maxLeft = Math.max(
			TOOLTIP_MARGIN,
			viewport.cssWidth - Math.min(TOOLTIP_MAX_WIDTH, viewport.cssWidth * 0.6) - TOOLTIP_MARGIN
		);
		const left = Math.min(maxLeft, Math.max(TOOLTIP_MARGIN, sx + TOOLTIP_OFFSET));
		const belowTop = sy + TOOLTIP_OFFSET;
		const fitsBelow = belowTop + tooltipHeight + TOOLTIP_MARGIN <= viewport.cssHeight;
		const top = fitsBelow
			? Math.max(TOOLTIP_MARGIN, belowTop)
			: Math.max(
					TOOLTIP_MARGIN,
					Math.min(
						viewport.cssHeight - tooltipHeight - TOOLTIP_MARGIN,
						sy - tooltipHeight - TOOLTIP_OFFSET
					)
				);
		return { left, top };
	});

	const sceneError = $derived(solverError || (solverStatus === 'error' ? 'error' : undefined));

	function clearSettleTimer(): void {
		if (settleTimer !== undefined) {
			clearTimeout(settleTimer);
			settleTimer = undefined;
		}
	}

	function clearAspectTimer(): void {
		if (aspectTimer !== undefined) {
			clearTimeout(aspectTimer);
			aspectTimer = undefined;
		}
	}

	function reportFreeAspect(
		nextViewport: ViewportSize,
		nextInsets: MapInsets,
		immediate: boolean
	): void {
		if (nextViewport.cssWidth <= 1 || nextViewport.cssHeight <= 1) return;
		const isFree = !scene || scene.config.grouping_keys.length === 0;
		if (!isFree) return;
		if (!immediate && !camera.isFitted && scene) return;
		// Opening or closing the in-flow worker dossier below lg resizes the surface
		// without changing the map's real viewport; never re-solve Free for selection.
		if (!immediate && cardOpen) return;
		if (
			!immediate &&
			typeof window !== 'undefined' &&
			lastAspectWindowSize &&
			window.innerWidth === lastAspectWindowSize.width &&
			window.innerHeight === lastAspectWindowSize.height
		) {
			return;
		}

		const emit = () => {
			const aspect = computeFreeAspect(nextViewport, nextInsets);
			if (typeof window !== 'undefined') {
				lastAspectWindowSize = { width: window.innerWidth, height: window.innerHeight };
			}
			if (aspect === lastReportedAspect) return;
			lastReportedAspect = aspect;
			onFreeAspectChange(aspect);
		};

		clearAspectTimer();
		if (immediate) {
			didReportInitialAspect = true;
			emit();
			return;
		}
		aspectTimer = setTimeout(() => {
			aspectTimer = undefined;
			emit();
		}, FREE_ASPECT_DEBOUNCE_MS);
	}

	const visibleNodeCount = $derived.by(() => {
		if (!scene) return 0;
		let count = 0;
		for (const node of scene.nodes) {
			if (!hiddenIds.has(node.id)) count += 1;
		}
		return count;
	});

	const visibleTieCount = $derived.by(() => {
		if (!scene) return 0;
		let count = 0;
		for (const edge of scene.edges) {
			if (hiddenIds.has(edge.source) || hiddenIds.has(edge.target)) continue;
			if (hiddenEdgeSet.has(edgeKey(edge.source, edge.target))) continue;
			count += 1;
		}
		return count;
	});

	const visibleHullCount = $derived(
		scene
			? scene.hulls.filter((h) => h.depth === 0 && !h.is_isolate_shelf && !h.is_community).length
			: 0
	);

	const visibleSubHullCount = $derived(scene ? scene.hulls.filter((h) => h.depth === 1).length : 0);

	function sameRenderedLabels(a: RenderedLabels, b: RenderedLabels): boolean {
		if (a.workers === b.workers && a.hulls === b.hulls) return true;
		if (a.workers.length !== b.workers.length || a.hulls.length !== b.hulls.length) return false;
		for (let i = 0; i < a.hulls.length; i += 1) {
			const ah = a.hulls[i];
			const bh = b.hulls[i];
			if (
				ah.hullId !== bh.hullId ||
				ah.text !== bh.text ||
				ah.box[0] !== bh.box[0] ||
				ah.box[1] !== bh.box[1] ||
				ah.box[2] !== bh.box[2] ||
				ah.box[3] !== bh.box[3]
			) {
				return false;
			}
		}
		for (let i = 0; i < a.workers.length; i += 1) {
			const aw = a.workers[i];
			const bw = b.workers[i];
			if (
				aw.nodeId !== bw.nodeId ||
				aw.text !== bw.text ||
				aw.box[0] !== bw.box[0] ||
				aw.box[1] !== bw.box[1] ||
				aw.box[2] !== bw.box[2] ||
				aw.box[3] !== bw.box[3]
			) {
				return false;
			}
		}
		return true;
	}

	function drawFrame(now: number): void {
		if (!canvasElement || viewport.cssWidth <= 1 || viewport.cssHeight <= 1) return;
		const moving = camera.isPanning || camera.animating || isSettling;
		renderer.render(canvasElement, camera.camera, renderState, now, moving);
		if (!moving) {
			const nextLabels = renderer.getRenderedLabels();
			if (!sameRenderedLabels(renderedLabels, nextLabels)) {
				renderedLabels = nextLabels;
			}
			// The settle timer only requests a frame. Publish idle with the labels from that frame.
			paintedCamera = camera.camera;
		}
		const chromeMeasured =
			!floatingChrome.current ||
			(stripHeight > 0 && (keySize?.height ?? 0) > 0 && (dotKeySize?.height ?? 0) > 0);
		if (scene && chromeMeasured && !didNotifyReady) {
			didNotifyReady = true;
			sceneReady = true;
			onReady();
		} else if (scene && chromeMeasured && !sceneReady) {
			sceneReady = true;
		}
		if (renderer.isAnimating(now) || camera.animating) {
			scheduleRender();
		}
	}

	function scheduleRender(): void {
		if (rafHandle !== undefined || typeof requestAnimationFrame !== 'function') return;
		rafHandle = requestAnimationFrame((now) => {
			rafHandle = undefined;
			drawFrame(now);
		});
	}

	function bumpSettleTimer(): void {
		isSettling = true;
		clearSettleTimer();
		scheduleRender();
		settleTimer = setTimeout(() => {
			settleTimer = undefined;
			isSettling = false;
			scheduleRender();
		}, SETTLE_DELAY_MS);
	}

	function resetFrame(): void {
		if (!activeBounds || viewport.cssWidth <= 1 || viewport.cssHeight <= 1) return;
		camera.fitToBounds(activeBounds, viewport, insets, {
			animate: !reducedMotion,
			reducedMotion,
			setFramed: true
		});
		lastAppliedInsets = { ...insets };
		scheduleRender();
	}

	function reveal(workerId: string): void {
		const node = positionedById.get(workerId);
		if (!node || viewport.cssWidth <= 1 || viewport.cssHeight <= 1) return;
		camera.centerOnWorld(node.x, node.y, viewport, revealInsets, {
			animate: !reducedMotion,
			reducedMotion
		});
		scheduleRender();
	}

	function isTextControl(target: EventTarget | null): boolean {
		if (!(target instanceof HTMLElement)) return false;
		const tag = target.tagName;
		return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable;
	}

	function hitTestPointer(clientX: number, clientY: number): PositionedNode | null {
		if (!surfaceElement || !scene || viewport.cssWidth <= 1) return null;
		const rect = surfaceElement.getBoundingClientRect();
		const coarsePointer =
			typeof window !== 'undefined' && Boolean(window.matchMedia?.('(pointer: coarse)').matches);
		return renderer.hitTestNode(
			clientX - rect.left,
			clientY - rect.top,
			viewport,
			camera.camera,
			renderState,
			coarsePointer
		);
	}

	function handlePointerDown(event: PointerEvent): void {
		camera.startPan(event);
	}

	function handlePointerMove(event: PointerEvent): void {
		const wasPanning = camera.isPanning;
		camera.movePan(event);
		if (camera.isPanning) {
			bumpSettleTimer();
			if (hoveredId) onHover('');
			return;
		}
		if (wasPanning || camera.animating || !scene) return;
		const hit = hitTestPointer(event.clientX, event.clientY);
		const nextId = hit?.id ?? '';
		if (nextId !== hoveredId) onHover(nextId);
	}

	function handlePointerUp(event: PointerEvent): void {
		const wasPanning = camera.isPanning;
		camera.endPan(event);
		if (wasPanning) bumpSettleTimer();
	}

	function handlePointerCancel(event: PointerEvent): void {
		const wasPanning = camera.isPanning;
		camera.endPan(event);
		if (wasPanning) bumpSettleTimer();
	}

	function handlePointerLeave(): void {
		if (!camera.isPanning && hoveredId) onHover('');
	}

	function handleClick(event: MouseEvent): void {
		focusOnNode = false;
		if (camera.consumeDidDrag()) return;
		if (!scene) return;
		const hit = hitTestPointer(event.clientX, event.clientY);
		if (hit) {
			onSelect(hit.id);
		} else if (selectedId) {
			onSelect('');
		}
	}

	function handleDoubleClick(event: MouseEvent): void {
		if (!scene) return;
		const hit = hitTestPointer(event.clientX, event.clientY);
		if (!hit) resetFrame();
	}

	function handleKeydown(event: KeyboardEvent): void {
		if (isTextControl(event.target)) return;
		const action = interpretMapKey(event.key, event.shiftKey);
		if (!action) return;
		event.preventDefault();
		if (action.type === 'pan') {
			camera.panBy(action.dx, action.dy);
			bumpSettleTimer();
		} else if (action.type === 'zoom') {
			if (action.direction === 'in') camera.zoomIn();
			else camera.zoomOut();
			bumpSettleTimer();
		} else {
			onSelect('');
		}
	}

	function handleOverlayEscape(): void {
		const active = document.activeElement;
		onSelect('');
		if (typeof requestAnimationFrame === 'function') {
			requestAnimationFrame(() => {
				if (focusOnNode && !(active instanceof Element && document.contains(active))) {
					focusOnNode = false;
					surfaceElement?.focus();
				}
			});
		}
	}

	// Theme & CSS token observation
	$effect(() => {
		if (typeof document === 'undefined' || typeof MutationObserver === 'undefined') return;
		theme = readDocumentTheme();
		const observer = new MutationObserver(() => {
			const next = readDocumentTheme();
			if (next !== theme) theme = next;
			tokenVersion += 1;
		});
		observer.observe(document.documentElement, {
			attributes: true,
			attributeFilter: ['class', 'data-theme', 'data-assessment-palette', 'data-contrast']
		});
		const bump = () => {
			tokenVersion += 1;
		};
		const contrastQuery = window.matchMedia?.('(prefers-contrast: more)');
		const forcedQuery = window.matchMedia?.('(forced-colors: active)');
		contrastQuery?.addEventListener('change', bump);
		forcedQuery?.addEventListener('change', bump);
		return () => {
			observer.disconnect();
			contrastQuery?.removeEventListener('change', bump);
			forcedQuery?.removeEventListener('change', bump);
		};
	});

	// Non-passive wheel listener for smooth pointer-anchored zoom
	$effect(() => {
		const surface = surfaceElement;
		if (!surface) return;
		const onWheel = (event: WheelEvent) => {
			camera.handleWheel(event, surface.getBoundingClientRect());
			bumpSettleTimer();
		};
		surface.addEventListener('wheel', onWheel, { passive: false });
		return () => surface.removeEventListener('wheel', onWheel);
	});

	// ResizeObserver keeping canvas backing store, fitted framing, and free aspect synced
	$effect(() => {
		const surface = surfaceElement;
		const canvas = canvasElement;
		if (!surface || !canvas || typeof ResizeObserver === 'undefined') return;

		const measure = () => {
			untrack(() => {
				const nextViewport = renderer.resize(canvas);
				const sizeChanged =
					nextViewport.cssWidth !== viewport.cssWidth ||
					nextViewport.cssHeight !== viewport.cssHeight ||
					nextViewport.dpr !== viewport.dpr;
				if (!sizeChanged) return;
				viewport = nextViewport;

				const currentInsets = insets;
				const bounds = activeBounds;
				if (bounds && nextViewport.cssWidth > 1 && nextViewport.cssHeight > 1) {
					if (pendingFit) {
						pendingFit = false;
						camera.fitToBounds(bounds, nextViewport, currentInsets, {
							animate: false,
							reducedMotion,
							setFramed: true
						});
						lastAppliedInsets = { ...currentInsets };
					} else if (camera.handleResize(bounds, nextViewport, currentInsets)) {
						lastAppliedInsets = { ...currentInsets };
					}
				}
				const readyChrome =
					!floatingChrome.current ||
					(stripHeight > 0 && (keySize?.height ?? 0) > 0 && (dotKeySize?.height ?? 0) > 0);
				if (didReportInitialAspect) {
					reportFreeAspect(nextViewport, currentInsets, false);
				} else if (readyChrome) {
					reportFreeAspect(nextViewport, currentInsets, true);
				}
				scheduleRender();
			});
		};

		measure();
		const observer = new ResizeObserver(measure);
		observer.observe(surface);
		return () => observer.disconnect();
	});

	// Refit when floating chrome insets change while the camera is still fitted
	$effect(() => {
		const currentInsets = {
			top: insets.top,
			bottom: insets.bottom,
			left: insets.left,
			right: insets.right
		};
		const readyChrome =
			!floatingChrome.current ||
			(stripHeight > 0 && (keySize?.height ?? 0) > 0 && (dotKeySize?.height ?? 0) > 0);
		untrack(() => {
			if (
				!didReportInitialAspect &&
				readyChrome &&
				viewport.cssWidth > 1 &&
				viewport.cssHeight > 1
			) {
				reportFreeAspect(viewport, currentInsets, true);
			}
			if (!activeBounds || viewport.cssWidth <= 1 || viewport.cssHeight <= 1) return;
			if (camera.animating) return;
			// Any difference counts: the chrome can settle a few pixels after the first fit, and a
			// fitted map must hold the framing that Reset would give it (#768).
			if (
				lastAppliedInsets &&
				currentInsets.top === lastAppliedInsets.top &&
				currentInsets.bottom === lastAppliedInsets.bottom &&
				currentInsets.left === lastAppliedInsets.left &&
				currentInsets.right === lastAppliedInsets.right
			) {
				return;
			}
			if (camera.handleResize(activeBounds, viewport, currentInsets)) {
				lastAppliedInsets = currentInsets;
				scheduleRender();
			}
		});
	});

	// Scene updates & isolate camera capture/restore
	$effect(() => {
		const nextScene = scene;
		const nextWorksiteId = worksiteId;
		const nextIsolated = isolated;
		const nextReturnKey = isolateReturnKey;
		const nextHidden = hiddenIds;
		const isReduced = reducedMotion;

		untrack(() => {
			const enterIsolate = nextIsolated && !wasIsolated;
			const exitIsolate = !nextIsolated && wasIsolated;
			wasIsolated = nextIsolated;

			if (!nextScene) {
				if (hasSceneLoaded) {
					renderer.setScene(null, false);
					hasSceneLoaded = false;
					lastSceneRef = undefined;
					lastWorksiteId = '';
					lastModeKey = '';
					sceneReady = false;
					if (renderedLabels.workers.length > 0 || renderedLabels.hulls.length > 0) {
						renderedLabels = { workers: [], hulls: [] };
					}
					scheduleRender();
				}
				return;
			}

			const sceneChanged = nextScene !== lastSceneRef;
			const modeKey = nextScene.config.grouping_keys.join('|');
			const sameWorksite = hasSceneLoaded && lastWorksiteId === nextWorksiteId;
			const modeChanged = hasSceneLoaded && lastModeKey !== modeKey;
			const hadScene = hasSceneLoaded;
			const bounds = computeActiveBounds(nextScene, nextIsolated, nextHidden) ?? nextScene.bounds;
			const canFit = viewport.cssWidth > 1 && viewport.cssHeight > 1;

			if (enterIsolate && canFit) {
				camera.captureIsolateReturn(nextReturnKey, viewport);
			}

			if (sceneChanged) {
				renderer.setScene(nextScene, sameWorksite && !isReduced && hadScene);
			}

			if (enterIsolate) {
				if (canFit) {
					camera.fitToBounds(bounds, viewport, insets, {
						animate: !isReduced,
						reducedMotion: isReduced,
						setFramed: true
					});
					lastAppliedInsets = { ...insets };
				} else {
					pendingFit = true;
				}
			} else if (exitIsolate) {
				if (canFit) {
					camera.restoreIsolateReturn(nextReturnKey, viewport, nextScene.bounds, insets, isReduced);
					lastAppliedInsets = { ...insets };
				} else {
					pendingFit = true;
				}
			} else if (sceneChanged && (!hadScene || !sameWorksite || modeChanged || camera.isFitted)) {
				if (canFit) {
					camera.fitToBounds(bounds, viewport, insets, {
						animate: hadScene && sameWorksite && !isReduced,
						reducedMotion: isReduced,
						setFramed: true
					});
					lastAppliedInsets = { ...insets };
				} else {
					pendingFit = true;
				}
			}

			lastSceneRef = nextScene;
			lastWorksiteId = nextWorksiteId;
			lastModeKey = modeKey;
			hasSceneLoaded = true;
			scheduleRender();
		});
	});

	// Consume pending local relationship cues once a matching scene renders the edge.
	$effect(() => {
		if (!worksiteId || !scene || !sceneReady || scene.edges.length === 0) return;
		const visibleEdgeKeys = new Set(
			scene.edges
				.filter(
					(edge) =>
						!hiddenIds.has(edge.source) &&
						!hiddenIds.has(edge.target) &&
						!hiddenEdgeSet.has(edgeKey(edge.source, edge.target))
				)
				.map((edge) => canonicalPairKey(edge.source, edge.target))
		);
		const consumed = recentRelationship.consumeVisible(worksiteId, visibleEdgeKeys);
		if (consumed.length === 0) return;
		const duration = reducedMotion ? 1200 : MOTION_MS.travel;
		untrack(() => {
			for (const pairKey of consumed) {
				activeCueKeys.add(pairKey);
				const existing = cueTimers.get(pairKey);
				if (existing !== undefined) clearTimeout(existing);
				const timer = setTimeout(() => {
					cueTimers.delete(pairKey);
					activeCueKeys.delete(pairKey);
				}, duration);
				cueTimers.set(pairKey, timer);
			}
		});
	});

	// Re-render whenever scene, viewport, camera, renderState, or theme changes
	$effect(() => {
		void scene;
		void viewport.cssWidth;
		void viewport.cssHeight;
		void viewport.dpr;
		void camera.x;
		void camera.y;
		void camera.zoom;
		void camera.isPanning;
		void camera.animating;
		void renderState;
		void theme;
		scheduleRender();
	});

	onDestroy(() => {
		if (rafHandle !== undefined && typeof cancelAnimationFrame === 'function') {
			cancelAnimationFrame(rafHandle);
			rafHandle = undefined;
		}
		for (const timer of cueTimers.values()) clearTimeout(timer);
		cueTimers.clear();
		clearSettleTimer();
		clearAspectTimer();
	});
</script>

<div
	class="@container relative flex w-full flex-1 flex-col overflow-hidden lg:min-h-0"
	onfocusin={(event) => {
		focusOnNode = event.target !== surfaceElement;
	}}
>
	{@render children?.({ resetFrame, reveal })}

	<!-- eslint-disable-next-line svelte/no-unused-svelte-ignore -- the compiler's a11y warnings below are suppressed for a deliberate keyboard target; the accessible name is the aria-label. -->
	<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
	<div
		bind:this={surfaceElement}
		data-testid="relationship-map-surface"
		data-scene-ready={sceneReady ? 'true' : undefined}
		data-scene-revision={sceneKey}
		data-scene-bounds={scene
			? JSON.stringify(scene.bounds.map((v) => Number(v.toFixed(2))))
			: undefined}
		data-scene-error={sceneError}
		data-camera-idle={cameraIdle ? 'true' : undefined}
		data-camera-revision={camera.revision}
		data-camera-x={camera.x.toFixed(3)}
		data-camera-y={camera.y.toFixed(3)}
		data-camera-zoom={camera.zoom.toFixed(4)}
		data-camera-framed-zoom={camera.framedZoom.toFixed(4)}
		data-node-count={visibleNodeCount}
		data-tie-count={visibleTieCount}
		data-hull-count={visibleHullCount}
		data-sub-hull-count={visibleSubHullCount}
		data-layout-solves={solveCount}
		data-solver-status={solverStatus}
		data-solver-winner={solverWinner}
		role="application"
		aria-label={m.mapping_map_aria()}
		tabindex="0"
		class="relative order-2 w-full flex-1 touch-none overflow-hidden select-none focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-focus max-lg:min-h-56 lg:min-h-0"
		class:cursor-grab={!camera.isPanning}
		class:cursor-grabbing={camera.isPanning}
		onpointerdown={handlePointerDown}
		onpointermove={handlePointerMove}
		onpointerup={handlePointerUp}
		onpointercancel={handlePointerCancel}
		onlostpointercapture={camera.endCapture}
		onpointerleave={handlePointerLeave}
		onclick={handleClick}
		ondblclick={handleDoubleClick}
		onkeydown={handleKeydown}
	>
		<canvas
			bind:this={canvasElement}
			class="pointer-events-none absolute inset-0 block h-full w-full"
			aria-hidden="true"
		></canvas>

		{#if activeCueKeys.size > 0}
			<span data-tie-cued="true" aria-hidden="true" class="pointer-events-none sr-only"></span>
		{/if}

		{#if scene && emptyKind === undefined}
			<MapAccessibleOverlay
				{scene}
				{hiddenIds}
				{fadedIds}
				{ghostedIds}
				{renderedLabels}
				hulls={scene.hulls}
				{selectedId}
				{focusedId}
				tooltipId={tooltipWorker && tooltipPosition ? tooltipId : undefined}
				camera={camera.camera}
				{viewport}
				isInteracting={camera.isPanning || camera.animating}
				shouldSuppressClick={() => camera.didDrag}
				{onSelect}
				onFocusNode={(id) => {
					focusedId = id;
					const node = positionedById.get(id);
					if (node) {
						camera.centerOnWorld(node.x, node.y, viewport, revealInsets, {
							animate: !reducedMotion,
							reducedMotion,
							onlyIfOutside: true
						});
					}
				}}
				onBlurNode={(id) => {
					if (focusedId === id) focusedId = '';
				}}
				{onHover}
				onEscape={handleOverlayEscape}
			/>
		{/if}

		{#if tooltipWorker && tooltipPosition && emptyKind === undefined}
			<div
				id={tooltipId}
				role="tooltip"
				bind:clientHeight={tooltipHeight}
				class="pointer-events-none absolute z-[15] max-w-80 rounded-control bg-panel px-2 py-1 text-sm wrap-anywhere text-ink shadow-tooltip"
				style:left={`${tooltipPosition.left}px`}
				style:top={`${tooltipPosition.top}px`}
			>
				<div class="font-normal">{tooltipWorker.name}</div>
				<dl class="mt-0.5 grid grid-cols-[auto_1fr] gap-x-3 gap-y-0.5 text-xs">
					<dt class="text-ink-3">{m.mapping_table_assessment()}</dt>
					<dd class="flex items-center gap-2">
						<SwatchDot color={assessmentColorFor(tooltipWorker.assessment)} />
						{assessmentLabel(tooltipWorker.assessment)}
					</dd>
					<dt class="text-ink-3">{m.domain_relationships()}</dt>
					<dd class="num">{tooltipWorker.relationshipCount}</dd>
					{#each attributes as attribute (attribute.id)}
						<dt class="text-ink-3">{attribute.name}</dt>
						<dd>{formatValue(answerDisplay(attribute, tooltipWorker.attributes))}</dd>
					{/each}
				</dl>
			</div>
		{/if}
	</div>

	{#if emptyKind !== undefined}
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
