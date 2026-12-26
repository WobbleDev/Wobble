/**
 * The names on the map: which Workers are named, how large their names measure and where each
 * one sits. Names that stand at rest are placed once for a framing and frozen; from then on the
 * camera moves them by arithmetic. It says where every name goes; the canvas draws them.
 *
 * The canvas runs `followText` and `followScene` in effects of its own, in the order it needs.
 */
import { untrack } from 'svelte';
import { sceneText } from '../engine/scene.ts';
import { estimateTextSnapshot, type TextSnapshot } from '../engine/text.ts';
import { framingPadding } from '../engine/geometry.ts';
import type { WorkerGraphNode } from '../engine/graph.ts';
import {
	fontsLoadedFor,
	loadFonts,
	measureTextSnapshot,
	textFontRequests
} from '../labels/graph-text-metrics.ts';
import type { Box as LabelBox } from '../labels/graph-label-placement.ts';
import { boundsOf, type Rect } from '../labels/map-name-framing.ts';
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
import { attachName, freezeName, thawName, type FrozenName } from '../map-frozen-names.ts';
import { NARROW_BREAKPOINT } from '#lib/hooks/is-mobile.svelte.ts';
import type { GroupRegion, Point } from '../layout/graph-layout.ts';
import type { freeCanvasInsets } from '../layout/graph-free-canvas.ts';
import type { ManualGeometry, applyManual } from '../layout/graph-manual.ts';
import { drawnNodeRadius, screenFixed, showsLabel } from '../map-style.ts';
import type { MapViewModel } from '../map-view-model.ts';
import { flattenedRoutes } from './map-drawing.ts';
import type { PanZoom } from './map-pan-zoom.svelte.ts';

type Size = { width: number; height: number };
type Settled = ReturnType<typeof applyManual>;
type Frozen = {
	key: string;
	fit: string;
	names: Map<string, FrozenName>;
	regions: GroupRegion[];
	groupShift: ReadonlyMap<string, Point>;
};

/** What the names read from the canvas and tell it. */
export type MapNamesHost = {
	panZoom: () => Pick<
		PanZoom,
		'layer' | 'zoom' | 'panX' | 'panY' | 'framedZoom' | 'targetFor' | 'animating'
	>;
	/** The map surface, whose styles decide how large a name measures. */
	surfaceElement: () => HTMLElement | undefined;
	size: () => Size;
	chrome: () => ReturnType<typeof freeCanvasInsets>;
	floating: () => boolean;
	keySize: () => Size | undefined;
	dotKeySize: () => Size | undefined;

	viewModel: () => MapViewModel;
	grouped: () => boolean;
	/** The names that stand at rest and the group headings. */
	textStrings: () => ReturnType<typeof sceneText>;
	/** The first layout has its measurements. */
	measured: () => boolean;
	settled: () => Settled;
	/** The settled drawing has measured headings to place names around. */
	hasPacket: () => boolean;
	composed: () => boolean;
	/** The final paths, while they draw, and whether the camera is at their own fit. */
	routes: () => NonNullable<Settled['routes']> | undefined;
	packetScale: () => number | undefined;
	atReference: () => boolean;
	regions: () => GroupRegion[];
	counts: () => NameScene['counts'];
	visibleIds: () => ReadonlySet<string>;
	/** Which framing the frozen names belong to. */
	fitKey: () => string;
	groupShift: () => ManualGeometry['groupShift'];

	drawn: () => ReadonlyMap<string, Point>;
	landed: () => boolean;
	/** An Isolate move is under way. */
	isolating: () => boolean;
	/** The Workers drawn now, with the ones Isolate is fading out. */
	nodes: () => readonly WorkerGraphNode[];
	nameDuringMove: (id: string) => FrozenName | 'beside' | undefined;

	/** A dot's radius as drawn now, and before any counter-scaling. */
	radiusFor: (node: WorkerGraphNode) => number;
	baseRadiusFor: (node: WorkerGraphNode) => number;

	/** The camera is still checking its first framing against the names. */
	fittingNames: () => boolean;
	wholeMapZoom: () => number;
	/** The camera the whole-map names were last chosen at, and the one an Isolate move goes to. */
	nameAnchor: () => Camera | undefined;
	isolateTarget: () => Camera | undefined;
};

export function createMapNames(host: MapNamesHost) {
	/** The numeric text snapshot the layout was composed with: frozen until a layout or data trigger. */
	let textSnapshot = $state.raw<TextSnapshot | undefined>(undefined);
	let textSnapshotKey = '';

	/** Measures the strings now on the map; the conservative estimate stands in until fonts are ready. */
	function takeText() {
		const { names, headings, key } = untrack(() => host.textStrings());
		textSnapshotKey = key;
		const surface = host.surfaceElement();
		if (surface && typeof document !== 'undefined' && document.fonts) {
			const requests = textFontRequests(surface, names, headings);
			if (fontsLoadedFor(document.fonts, requests)) {
				textSnapshot = measureTextSnapshot(surface, names, headings);
				return;
			}
			// A face still on its way: stand on the estimate, and measure once it lands.
			void loadFonts(document.fonts, requests, 5000).then((loaded) => {
				if (loaded && textSnapshotKey === key) takeText();
			});
		}
		textSnapshot = estimateTextSnapshot(names, headings);
	}

	/** The first layout takes the fonts it can have, never waiting indefinitely. */
	function fontsForFirstLayout(): Promise<boolean> {
		const { names, headings } = untrack(() => host.textStrings());
		const surface = host.surfaceElement();
		return surface && document.fonts
			? loadFonts(document.fonts, textFontRequests(surface, names, headings), 1000)
			: Promise.resolve(false);
	}

	/** Fonts have arrived: a first layout that used estimated text is measured again. */
	function retakeEstimate() {
		untrack(() => {
			if (textSnapshot?.source === 'estimate') takeText();
		});
	}

	/** A rename or a changed count is a data trigger: it takes a fresh snapshot. */
	function followText() {
		const key = host.textStrings().key;
		untrack(() => {
			if (host.measured() && key !== textSnapshotKey) takeText();
		});
	}

	/** Floating keys in map coordinates at the camera being evaluated. */
	function nameChrome(camera: Camera): LabelBox[] {
		return floatingKeyBoxes(
			{
				floating: host.floating(),
				width: host.size().width,
				height: host.size().height,
				keySize: host.keySize(),
				dotKeySize: host.dotKeySize()
			},
			camera
		);
	}

	const cameraNow = (): Camera => {
		const { zoom, panX, panY } = host.panZoom();
		return { zoom, panX, panY };
	};

	/** Screen-fixed names must fit the current usable canvas at whole-map framing. */
	function nameViewport(): LabelBox | undefined {
		return wholeMapViewport({
			isolated: host.viewModel().isolated,
			camera: cameraNow(),
			framedZoom: host.panZoom().framedZoom,
			surface: host.size(),
			chrome: host.chrome()
		});
	}

	/** Whether any drawn name crosses the canvas edge or a floating key; undefined with no map. */
	function clipped(): boolean | undefined {
		const panZoom = host.panZoom();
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

	/**
	 * Names stand inside the dots' extent where a clear spot allows it, so a name at the edge of
	 * a Free map does not run off the canvas. Free only; Isolate has its own framing.
	 */
	const nameBounds = $derived.by((): LabelBox | undefined => {
		const viewModel = host.viewModel();
		if (host.grouped() || viewModel.isolated) return undefined;
		const box = boundsOf(
			viewModel.visibleNodes.flatMap((node) => {
				const point = host.settled().positions.get(node.id);
				return point ? [{ left: point.x, top: point.y, right: point.x, bottom: point.y }] : [];
			})
		);
		return box && { left: box.x, top: box.y, right: box.x + box.width, bottom: box.y + box.height };
	});

	/** Flattened final paths, for names to stand clear of: only the ties, never the leaders. */
	const routeSegments = $derived(flattenedRoutes(host.routes(), host.packetScale()));

	/** What a name placement reads from the drawing, as it is at the moment the placement runs. */
	const nameScene: NameScene = {
		get viewModel() {
			return host.viewModel();
		},
		get grouped() {
			return host.grouped();
		},
		get composed() {
			return host.composed();
		},
		radiusFor: (node) => host.radiusFor(node),
		screenFixed,
		showsLabel: (id) => showsLabel(id, host.viewModel()),
		get textSnapshot() {
			return textSnapshot;
		},
		get regions() {
			return host.regions();
		},
		get counts() {
			return host.counts();
		},
		get drawn() {
			return host.drawn();
		},
		get settledPositions() {
			return host.settled().positions;
		},
		get nameBounds() {
			return nameBounds;
		},
		camera: cameraNow,
		viewport: nameViewport,
		chrome: nameChrome,
		chromeAtFit: (zoom, frame) =>
			nameChrome(
				host.panZoom().targetFor(frame, framingPadding, undefined, zoom) ?? {
					zoom,
					panX: 0,
					panY: 0
				}
			),
		get routeSegments() {
			return routeSegments;
		},
		get atReference() {
			return host.atReference();
		},
		// Below the Narrow tier the drawing is too small to hold every resting name
		// clear of the others, so a name that cannot be placed cleanly is dropped
		// rather than overprinted (the card and map table still name the Worker).
		get narrow() {
			const { width } = host.size();
			return width > 0 && width < NARROW_BREAKPOINT;
		}
	};

	const placeAll = (scene: NameScene) =>
		placeAllNames(scene, host.hasPacket() ? host.settled().composition : undefined, freeKept);

	/**
	 * The side and ring each standing name chose at the anchor camera. Placement at another
	 * zoom replays these while the spot stays clear, so zooming does not rearrange names.
	 */
	const freeKept = $derived.by(() => {
		const anchor = host.nameAnchor();
		if (!anchor || host.grouped() || host.viewModel().isolated) return undefined;
		return keptNames(nameScene, anchor);
	});

	/**
	 * Which scene the standing names belong to: the automatic arrangement, the strings
	 * reserved for names, the visible set and Isolate's focus. A manual move is not in it.
	 */
	const sceneKey = $derived(
		[
			host.settled().revision,
			host.textStrings().key,
			[...host.visibleIds()].sort().join(','),
			host.viewModel().isolated ? host.viewModel().selectedId : ''
		].join('|')
	);

	let frozen = $state.raw<Frozen | undefined>(undefined);
	/** The last whole-map freeze, which the way out of Isolate returns to. */
	let wholeMap: Frozen | undefined;

	/** The standing names among those placed, kept in a form the camera can thaw. */
	function freezeStanding(
		placed: ReadonlyMap<string, PlacedName>,
		zoom: number,
		radiusFor: (node: WorkerGraphNode) => number
	): Map<string, FrozenName> {
		const viewModel = host.viewModel();
		const standing = viewModel.isolated ? viewModel.labelIds : viewModel.restingLabelIds;
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- built whole, then returned
		const names = new Map<string, FrozenName>();
		for (const node of viewModel.visibleNodes) {
			const name = placed.get(node.id);
			const dot = host.drawn().get(node.id);
			if (!name || !dot || !standing.has(node.id)) continue;
			names.set(node.id, freezeName(name, dot, radiusFor(node), zoom));
		}
		return names;
	}

	/** The standing names, searched once for the scene as framed and kept. */
	function freeze() {
		untrack(() => {
			const placed = placeAll(nameScene);
			const names = freezeStanding(placed, host.panZoom().zoom, host.radiusFor);
			const next = {
				key: sceneKey,
				fit: host.fitKey(),
				names,
				regions: host.regions(),
				// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a copy, published inside one raw value
				groupShift: new Map(host.groupShift())
			};
			frozen = next;
			if (!host.viewModel().isolated) wholeMap = next;
		});
	}

	let steadyFrame: number | undefined;
	let error = $state<string | undefined>();
	let onFrozen: (() => void) | undefined;

	function cancelFreeze() {
		if (steadyFrame !== undefined) cancelAnimationFrame(steadyFrame);
	}

	/** Freezes the names once the camera has stopped travelling and the dots rest. */
	function scheduleFreeze() {
		cancelFreeze();
		let frames = 0;
		error = undefined;
		const step = () => {
			steadyFrame = undefined;
			if (host.panZoom().animating || !host.landed() || host.fittingNames()) {
				if (frames++ >= 180) {
					error = 'Map preparation did not complete within 180 frames';
					return;
				}
				steadyFrame = requestAnimationFrame(step);
				return;
			}
			freeze();
			const ready = onFrozen;
			onFrozen = undefined;
			ready?.();
		};
		steadyFrame = requestAnimationFrame(step);
	}

	/** A rename, a changed resting set or a filter after the first reading takes a fresh freeze. */
	function followScene() {
		const key = sceneKey;
		untrack(() => {
			if (frozen && frozen.key !== key && host.measured()) scheduleFreeze();
		});
	}

	/** The boxes of the names that stand at rest on the settled Free arrangement at a zoom. */
	function restingBoxes(zoom: number, frame: Rect): Rect[] {
		const kept = frozen;
		// Once the names are frozen, a reset reads them by arithmetic; the placement search
		// is only for the first framing of a scene.
		if (!kept || kept.key !== sceneKey) return placedRestingNameBoxes(nameScene, zoom, frame);
		return host.viewModel().visibleNodes.flatMap((node) => {
			const name = kept.names.get(node.id);
			const dot = host.settled().positions.get(node.id);
			if (!name || !dot) return [];
			const { box } = thawName(name, dot, host.baseRadiusFor(node), zoom);
			return [
				{ x: box.left, y: box.top, width: box.right - box.left, height: box.bottom - box.top }
			];
		});
	}

	/**
	 * Target-camera frozen names computed once when entering or leaving Isolate so
	 * newly revealed labels stay continuously anchored and fade in smoothly during the zoom.
	 */
	const isolatePreview = $derived.by((): ReadonlyMap<string, FrozenName> | undefined => {
		const target = host.isolating() ? host.isolateTarget() : undefined;
		if (!target) return undefined;
		const isolated = host.viewModel().isolated;
		if (!isolated && wholeMap?.key === sceneKey) return wholeMap.names;
		const wholeZoom = isolated ? host.wholeMapZoom() : target.zoom;
		const radiusFor = (node: WorkerGraphNode) =>
			drawnNodeRadius(host.baseRadiusFor(node), target.zoom, wholeZoom);
		const placed = placeAll({ ...nameScene, radiusFor, camera: () => target });
		return freezeStanding(placed, target.zoom, radiusFor);
	});

	/** A name with no kept place, attached beside its dot. */
	function beside(node: WorkerGraphNode, dot: Point, zoom: number): PlacedName {
		const size = textSnapshot?.names.get(node.id) ?? { width: 60, height: 14 };
		return attachName(dot, host.radiusFor(node), size, zoom);
	}

	/**
	 * The names drawn: the frozen standing names thawed at the camera by arithmetic, and a
	 * selected or hovered name outside them attached beside its dot. During an Isolate glide,
	 * existing and fading names stay thawed live against the zoom, and arriving names thaw
	 * from the target scene's frozen placements so nothing vanishes or snaps.
	 */
	const placements = $derived.by(() => placeNames());
	function placeNames(): Map<string, PlacedName> {
		if (host.isolating()) {
			const zoom = host.panZoom().zoom;
			// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a derived value's local result, never mutated afterwards
			const placed = new Map<string, PlacedName>();
			for (const node of host.nodes()) {
				const dot = host.drawn().get(node.id);
				const name = dot && host.nameDuringMove(node.id);
				if (!name) continue;
				placed.set(
					node.id,
					name === 'beside'
						? beside(node, dot, zoom)
						: thawName(name, dot, host.radiusFor(node), zoom)
				);
			}
			return placed;
		}
		const kept = frozen;
		if (!kept || kept.key !== sceneKey) return placeAll(nameScene);
		const viewModel = host.viewModel();
		const zoom = host.panZoom().zoom;
		// eslint-disable-next-line svelte/prefer-svelte-reactivity -- a derived value's local result, never mutated afterwards
		const placed = new Map<string, PlacedName>();
		for (const node of viewModel.visibleNodes) {
			if (!viewModel.labelIds.has(node.id) || !showsLabel(node.id, viewModel)) continue;
			const dot = host.drawn().get(node.id);
			if (!dot) continue;
			const name = kept.names.get(node.id);
			if (name) {
				placed.set(node.id, thawName(name, dot, host.radiusFor(node), zoom));
			} else if (node.id === viewModel.selectedId || node.id === viewModel.hoveredId) {
				placed.set(node.id, beside(node, dot, zoom));
			}
		}
		return placed;
	}

	return {
		/** How large every name and heading measures. */
		get text() {
			return textSnapshot;
		},
		/** Where each drawn name goes now. */
		get placements() {
			return placements;
		},
		/** The standing names, if they were frozen for the scene on screen. */
		get frozen() {
			return frozen?.key === sceneKey ? frozen : undefined;
		},
		/** The whole map's freeze, while it still fits the scene. */
		get wholeMap() {
			return wholeMap?.key === sceneKey ? wholeMap : undefined;
		},
		/** Every freeze, stale or not, for the marks an Isolate move starts from. */
		get lastNames() {
			return frozen?.names;
		},
		/** The names an Isolate move is on its way to, once the camera has its target. */
		get nextNames() {
			return isolatePreview;
		},
		get error() {
			return error;
		},
		takeText,
		fontsForFirstLayout,
		retakeEstimate,
		followText,
		followScene,
		/** Freezes the names at the next steady frame, then says so. */
		freezeThen(ready: () => void) {
			onFrozen = ready;
			scheduleFreeze();
		},
		restingBoxes,
		clipped,
		stop: cancelFreeze
	};
}
