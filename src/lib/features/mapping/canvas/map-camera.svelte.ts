/**
 * Where the map's camera stands: the first framing, the framing of every later scene, a
 * resize, Isolate and the way back, Reset, and the nudge that keeps a selected Worker clear
 * of its card. It moves the camera through the shared pan and zoom and never moves a dot.
 *
 * The canvas runs `applyInsets`, `followSize`, `follow` and `followSelection` in effects of
 * its own. What each reads through the host inside that call is what re-runs it, so a host
 * member stays a getter for one fact: reading more there would restart a framing under way.
 */
import { untrack } from 'svelte';
import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
import { framingPadding, labelGap } from '../engine/geometry.ts';
import type { Camera } from '../labels/map-name-placement.ts';
import { boundsOf, frameWithNames, type Rect } from '../labels/map-name-framing.ts';
import type { Point } from '../layout/graph-layout.ts';
import { afterMeasuredMapSurface } from '../map-readiness.ts';
import { cameraForSize, isolateFitPadding, referenceFromCamera } from '../map-view-model.ts';
import { computeDossierPanOffset, type ScreenRect } from './dossier-pan.ts';
import { resolveIsolateReturn, type IsolateReturnSnapshot } from './isolate-return.ts';
import type { PanZoom } from './map-pan-zoom.svelte.ts';

/** How long Isolate's glide takes, in ms: long enough to read as travel, short enough to feel direct. */
export const isolateGlideMs = 420;

/** The most a Free map is enlarged when it is framed: a sparse map keeps its natural size. */
const freeFitCap = 1.2;

type Size = { width: number; height: number };

/** The selected dot, its name and what docks over the canvas, in screen pixels. */
export type DossierBoxes = {
	dot: ScreenRect;
	name: ScreenRect | undefined;
	canvas: ScreenRect;
	obstacles: readonly ScreenRect[];
};

/** What the camera reads from the canvas and tells it. */
export type MapCameraHost = {
	panZoom: () => Pick<
		PanZoom,
		| 'zoom'
		| 'panX'
		| 'panY'
		| 'framedZoom'
		| 'layer'
		| 'animating'
		| 'setInsets'
		| 'setView'
		| 'resetView'
		| 'centreOn'
		| 'fitTo'
		| 'targetFor'
		| 'glideTo'
	>;
	reducedMotion: () => boolean;

	/** The live canvas, and the part of it that floating controls leave free. */
	size: () => Size;
	freeCanvas: () => Rect;
	/** The canvas the map was laid out for: a new object for every layout. */
	layoutCanvas: () => Size & { key: string };
	/** The layout the map should have; framing waits until `layoutCanvas` belongs to it. */
	layoutKey: () => string;
	/** Whether the canvas has been measured for the first time. */
	measured: () => boolean;

	/** Everything that asks for a new framing. A drag is not in it. */
	fitKey: () => string;
	/** The scene without Isolate: a saved camera is only valid for the same one. */
	returnKey: () => string;
	/** Counts kept drags: the first framing is no longer Reset's after one. */
	manualRevision: () => number;
	isolated: () => boolean;
	grouped: () => boolean;
	/** The drawing came with its own fit, where its names and headings were placed. */
	composed: () => boolean;
	composedCap: () => number | undefined;
	/** The extent to frame, and the whole map's while Isolate draws only a part. */
	frame: () => Rect | undefined;
	wholeFrame: () => Rect | undefined;
	/** Every drawn dot at rest, with its radius before zoom. */
	dots: () => readonly (Point & { radius: number })[];

	/** The dots rest on the arrangement. */
	landed: () => boolean;
	/** The boxes of the names that stand at rest at a zoom. */
	restingNameBoxes: (zoom: number, frame: Rect) => Rect[];
	/** Whether a drawn name crosses the edge or a floating key; undefined with no map. */
	namesClipped: () => boolean | undefined;

	/** A new framing begins over a drawn map. */
	onReframe: () => void;
	/** The camera has its final target, so the drawing can be announced once it arrives. */
	onFramed: () => void;
	/** The very first framing of a whole map has been placed. */
	onFirstFrame: () => void;

	selectedId: () => string;
	sceneReady: () => boolean;
	/** Isolate's fade in or out is under way. */
	isolateMoving: () => boolean;
	/** The card docks over the canvas rather than below it. */
	docked: () => boolean;
	dossierBoxes: (id: string) => DossierBoxes | undefined;
};

export function createMapCamera(host: MapCameraHost) {
	const panZoom = {
		get now() {
			return host.panZoom();
		}
	};
	const current = (): Camera => {
		const { zoom, panX, panY } = panZoom.now;
		return { zoom, panX, panY };
	};
	const layoutSize = (): Size => {
		const { width, height } = host.layoutCanvas();
		return { width, height };
	};

	/** The whole-map framing's zoom, kept during Isolate so dot counter-scaling stays anchored. */
	let wholeMapZoom = $state(1);
	/**
	 * What the camera was last framed for. Empty until the first framing: until then the
	 * drawing waits unseen, because it would otherwise show for a frame or two at the
	 * unframed camera, a fragment in a corner, before the fitted map replaces it.
	 */
	let framedKey = $state('');
	/** The first framing is still being checked against the names as drawn. */
	let fittingNames = $state(false);
	/**
	 * The camera Free's standing names chose their side and ring at. Ordinary zoom, pan, hover
	 * and selection leave it alone; a fit or Reset moves it.
	 */
	let nameAnchor = $state<Camera | undefined>();
	/** Where Isolate's glide is heading, for the names that arrive with it. */
	let isolateTarget = $state.raw<Camera | undefined>(undefined);

	/** The same as `framedKey`, read without making `follow` depend on its own write. */
	let fittedKey = '';
	let nameFitFrame: number | undefined;
	/** Whether the last framing was Isolate's, so the framing that leaves it glides back. */
	let fitWasIsolated = false;
	/** The exact camera captured once before entering Isolate. */
	let isolateReturn: IsolateReturnSnapshot | undefined;
	/** Leaving Isolate must not nudge the Worker it leaves selected. */
	let suppressNudge = false;
	let lastNudgedId = '';
	/**
	 * The camera a Free map's first framing settled on, once its standing names were fitted
	 * clear of the canvas edge and the floating keys, and the canvas size it is valid for.
	 * Reset returns to it: a name keeps its offset from its dot on screen, so any other pan
	 * can stand one under a key it was placed clear of (#190).
	 */
	let freeFraming: { key: string; size: string; revision: number; camera: Camera } | undefined;

	const sizeKey = () => `${host.size().width}x${host.size().height}`;

	function savedFreeFraming(): Camera | undefined {
		if (
			freeFraming?.key !== host.fitKey() ||
			freeFraming.size !== sizeKey() ||
			freeFraming.revision !== host.manualRevision()
		)
			return undefined;
		return freeFraming.camera;
	}

	/** Anchor Free's standing names at a camera, or drop the anchor outside Free. */
	function anchorNames(at?: Camera) {
		// Isolate refits the drawn set to the free canvas and has no whole-map framing to
		// anchor to, so its names are placed anew at each camera, as they always were.
		nameAnchor = host.grouped() || host.isolated() ? undefined : at ? { ...at } : current();
	}

	/** Every drawn dot's extent, with room around each dot. */
	function dotBounds(margin: (radius: number) => number): Rect | undefined {
		return boundsOf(
			host.dots().map(({ x, y, radius }) => {
				const room = margin(radius);
				return { left: x - room, top: y - room, right: x + room, bottom: y + room };
			})
		);
	}
	const isolatedBounds = () => dotBounds((radius) => radius + labelGap);

	/** Free: the dots' frame with the names that stand at rest, and the zoom they fit at. */
	const withNames = (dots: Rect, zoomFor: (frame: Rect) => number | undefined) =>
		frameWithNames({ dots, namesAt: host.restingNameBoxes, zoomFor });

	/** Makes a zoom the view's 100%, whichever way the camera then arrives. */
	function setWholeMapZoom(zoom: number) {
		panZoom.now.framedZoom = zoom;
		wholeMapZoom = zoom;
	}

	/** Isolate's travel, in or out: one glide the fades follow. */
	function glideIsolate(target: Camera) {
		isolateTarget = target;
		panZoom.now.glideTo(target, { start: performance.now(), duration: isolateGlideMs });
	}

	/** Finish whole-map framing against the names the renderer actually placed. */
	function finishNameFit(bounds: Rect) {
		if (nameFitFrame !== undefined) cancelAnimationFrame(nameFitFrame);
		fittingNames = true;
		let attempts = 0;
		let clearFrames = 0;
		const check = () => {
			const view = panZoom.now;
			if (!host.landed() || view.animating) {
				nameFitFrame = requestAnimationFrame(check);
				return;
			}
			const clipped = host.namesClipped();
			if (clipped === false && clearFrames++ < 2) {
				nameFitFrame = requestAnimationFrame(check);
				return;
			}
			if (clipped) clearFrames = 0;
			if (clipped && attempts++ < 24) {
				const target = view.targetFor(bounds, framingPadding, undefined, view.zoom * 0.97);
				if (target) {
					view.framedZoom = target.zoom;
					view.setView(target);
					if (!host.grouped()) anchorNames(target);
					nameFitFrame = requestAnimationFrame(check);
					return;
				}
			}
			nameFitFrame = undefined;
			fittingNames = false;
			// The camera is final only now, so this is where Free's names take their anchor.
			if (!host.grouped()) {
				anchorNames();
				freeFraming = {
					key: untrack(host.fitKey),
					revision: host.manualRevision(),
					size: sizeKey(),
					camera: current()
				};
			}
			host.onFramed();
		};
		nameFitFrame = requestAnimationFrame(check);
	}

	// A resize refits the camera, not the arrangement. The camera shown is a pure
	// function of the live size: a reference camera, held in the layout canvas's
	// frame, scaled by how far the canvas has since shrunk or grown. The organizer's
	// own pan and zoom (and the framing) update the reference. Isolate's fit already
	// follows the free canvas, so there the camera is only read.
	let referenceCamera: Camera = { zoom: 1, panX: 0, panY: 0 };
	/** The whole-map framing at the layout size; a resize scales it with the camera. */
	let referenceFramedZoom = 1;
	let shownCamera: Camera | undefined;
	let shownLayout: object | undefined;

	const referenceZoom = (zoom: number, layout: Size, live: Size) =>
		referenceFromCamera({ camera: { zoom, panX: 0, panY: 0 }, layout, live }).zoom;

	/** Runs whenever the canvas, the layout or the camera changes. */
	function followSize() {
		const live = host.size();
		const layout = layoutSize();
		const shown = current();
		const isolated = host.isolated();
		untrack(() => {
			const view = panZoom.now;
			const relaid = shownLayout !== host.layoutCanvas();
			const changed =
				!shownCamera ||
				shown.zoom !== shownCamera.zoom ||
				shown.panX !== shownCamera.panX ||
				shown.panY !== shownCamera.panY;
			shownLayout = host.layoutCanvas();
			if (changed || relaid || isolated) {
				referenceCamera = referenceFromCamera({ camera: shown, layout, live });
				referenceFramedZoom = referenceZoom(view.framedZoom, layout, live);
				shownCamera = shown;
				return;
			}
			// The 100% follows the window too, or the zoom limits — set from it —
			// stay at the old size: a shrunk window left the camera pinned at the
			// floor, and the wheel could not zoom out at all.
			setWholeMapZoom(
				cameraForSize({
					reference: { zoom: referenceFramedZoom, panX: 0, panY: 0 },
					layout,
					live
				}).zoom
			);
			view.setView(cameraForSize({ reference: referenceCamera, layout, live }));
			shownCamera = current();
		});
	}

	/** Keeps the camera a whole map was left at, so leaving Isolate can return to it. */
	function captureReturn() {
		const camera = current();
		const layout = layoutSize();
		const live = host.size();
		const { framedZoom } = panZoom.now;
		isolateReturn = {
			key: host.returnKey(),
			camera,
			framedZoom,
			...live,
			layout,
			reference: referenceFromCamera({ camera, layout, live }),
			referenceFramedZoom: referenceZoom(framedZoom, layout, live)
		};
	}

	/** Isolate frames its neighbourhood with the shared camera rather than moving dots. */
	function frameIsolate(first: boolean) {
		const view = panZoom.now;
		if (first) {
			const whole = host.wholeFrame();
			const camera =
				whole && view.targetFor(whole, framingPadding, host.grouped() ? undefined : freeFitCap);
			if (camera) wholeMapZoom = camera.zoom;
		}
		const bounds = isolatedBounds();
		const camera = bounds && view.targetFor(bounds, isolateFitPadding, wholeMapZoom * 3);
		nameAnchor = undefined;
		if (camera) {
			view.framedZoom = camera.zoom;
			if (first || host.reducedMotion()) view.setView(camera);
			else glideIsolate(camera);
		} else {
			view.framedZoom = 1;
			view.resetView();
		}
		host.onFramed();
	}

	/** The camera to go back to when Isolate ends: the one it was left at, or Free's framing. */
	function takeReturn(grouped: boolean): (Camera & { framedZoom: number }) | undefined {
		const exact = resolveIsolateReturn(isolateReturn, {
			key: host.returnKey(),
			...host.size(),
			layout: layoutSize()
		});
		isolateReturn = undefined;
		suppressNudge = true;
		if (exact) return { ...exact.camera, framedZoom: exact.framedZoom };
		const saved = grouped ? undefined : savedFreeFraming();
		return saved && { ...saved, framedZoom: saved.zoom };
	}

	/**
	 * Re-frames when the visible set, Isolate's focus or the layout changes. A dot drag changes
	 * the arrangement without changing the key, and must not jump the camera under the pointer.
	 * Returns what stops a framing that a newer one replaces.
	 */
	function follow(): (() => void) | undefined {
		const key = host.fitKey();
		if (
			!host.measured() ||
			!panZoom.now.layer ||
			host.layoutCanvas().key !== host.layoutKey() ||
			key === fittedKey
		)
			return undefined;

		const first = fittedKey === '';
		const isolated = host.isolated();
		const leaving = fitWasIsolated;
		const entering = !fitWasIsolated && isolated;
		fitWasIsolated = isolated;

		if (!first) host.onReframe();
		if (entering && !isolateReturn) captureReturn();

		const afterMeasured = (frame: () => void) =>
			afterMeasuredMapSurface(
				() => ({
					surface: host.size(),
					svg: panZoom.now.layer?.ownerSVGElement?.getBoundingClientRect()
				}),
				() => {
					fittedKey = key;
					framedKey = key;
					frame();
				}
			);

		if (isolated) return afterMeasured(() => frameIsolate(first));

		const grouped = host.grouped();
		const cap = grouped ? host.composedCap() : freeFitCap;
		const target = host.frame();
		const still = host.reducedMotion();

		/** Places or starts the camera for a whole map; the camera it chose, if any. */
		const place = (view: ReturnType<MapCameraHost['panZoom']>): Camera | undefined => {
			// The first frame is placed at once, so no animation is still moving under the pointer
			// when the organizer starts to interact. A composed drawing goes to its packet's own
			// fit every time: its names were placed there, and framing the rendered box instead
			// can leave a reused name under a floating key (#210).
			const atOnce = first || Boolean(still && grouped && host.composed() && target);
			// Reduced motion frames the real rendered box once the static pass has painted it.
			if (still && !atOnce) {
				const drawn = view.layer?.getBBox();
				return (
					drawn &&
					view.fitTo(
						{ x: drawn.x, y: drawn.y, width: drawn.width, height: drawn.height },
						framingPadding,
						cap
					)
				);
			}
			// Only here: placing the resting names is a search, and the drawn box above needs none.
			const named =
				target && !grouped
					? withNames(target, (box) => view.targetFor(box, framingPadding, cap)?.zoom)
					: undefined;
			const box = named?.frame ?? target;
			const zoomCap = named?.zoom ?? cap;
			if (atOnce) return box && view.fitTo(box, framingPadding, zoomCap);
			return box && view.targetFor(box, framingPadding, zoomCap);
		};

		const cancel = afterMeasured(() => {
			const view = panZoom.now;
			const back = leaving ? takeReturn(grouped) : undefined;
			if (back) {
				const { framedZoom, ...camera } = back;
				setWholeMapZoom(framedZoom);
				if (!grouped) anchorNames(camera);
				if (still) view.setView(camera);
				else glideIsolate(camera);
			} else {
				const camera = place(view);
				if (camera) {
					setWholeMapZoom(camera.zoom);
					if (!grouped) anchorNames(camera);
					if (!first && !still) {
						if (leaving) glideIsolate(camera);
						else view.glideTo(camera, { start: performance.now(), duration: MOTION_MS.slow });
					}
				}
			}
			if (grouped) anchorNames();
			// A composed drawing keeps its packet's fit. Lowering the camera for a clipping name
			// would draw it off-reference, and the published report would no longer describe it.
			if (target && !host.composed()) finishNameFit(target);
			else host.onFramed();
			if (first) host.onFirstFrame();
		});
		return () => {
			cancel();
			if (nameFitFrame !== undefined) cancelAnimationFrame(nameFitFrame);
			nameFitFrame = undefined;
			fittingNames = false;
		};
	}

	/** Nudges a newly selected Worker's dot and name clear of what docks over the canvas. */
	function followSelection(): (() => void) | undefined {
		const id = host.selectedId();
		if (!id) {
			lastNudgedId = '';
			suppressNudge = false;
			return undefined;
		}
		if (
			id === lastNudgedId ||
			host.isolated() ||
			host.isolateMoving() ||
			suppressNudge ||
			!host.sceneReady() ||
			!host.docked()
		)
			return undefined;
		lastNudgedId = id;
		const frame = requestAnimationFrame(() => {
			if (host.selectedId() !== id || host.isolated() || host.isolateMoving()) return;
			const boxes = host.dossierBoxes(id);
			if (!boxes) return;
			const { dot, name, canvas, obstacles } = boxes;
			const target = name
				? {
						left: Math.min(dot.left, name.left),
						top: Math.min(dot.top, name.top),
						right: Math.max(dot.right, name.right),
						bottom: Math.max(dot.bottom, name.bottom)
					}
				: dot;
			const offset = computeDossierPanOffset({ target, dot, canvas, obstacles, clearance: 12 });
			if (!offset || (offset.dx === 0 && offset.dy === 0)) return;
			const { zoom, panX, panY } = current();
			travel({ zoom, panX: panX + offset.dx, panY: panY + offset.dy }, MOTION_MS.base);
		});
		return () => cancelAnimationFrame(frame);
	}

	/** Goes to a camera; true when it glides there rather than jumping. */
	function travel(camera: Camera, duration: number): boolean {
		if (host.reducedMotion()) {
			panZoom.now.setView(camera);
			return false;
		}
		panZoom.now.glideTo(camera, { start: performance.now(), duration });
		return true;
	}

	/** Centres a point in the free canvas at the zoom shown; true when it glides there. */
	function goTo(point: Point): boolean {
		const view = panZoom.now;
		const box = { x: point.x, y: point.y, width: 0, height: 0 };
		const camera = view.targetFor(box, 0, undefined, view.zoom);
		return camera !== undefined && travel(camera, MOTION_MS.slow);
	}

	/**
	 * Recovers the view: the drawn Workers are centred in the free canvas at the view's 100%
	 * (the whole-map framing), so a panned-away map — and an isolated neighbourhood — comes
	 * back whole. It never changes what is drawn, so it never leaves Isolate.
	 */
	function reset() {
		const view = panZoom.now;
		const bounds = dotBounds(() => 0);
		if (!bounds) {
			view.resetView();
			return;
		}
		if (host.isolated()) {
			view.centreOn(isolatedBounds() ?? bounds);
			return;
		}
		const frame = host.frame();
		// A Free map resets to the frame that holds its resting names too, at the whole-map
		// framing's zoom or, when the window has since shrunk, only as much lower as they need.
		if (frame && !host.grouped()) {
			// On the canvas the map was framed for, Reset goes back to that framing itself. A
			// resized canvas, or one a card covers, is framed afresh to the frame that holds its names.
			const saved = savedFreeFraming();
			const free = host.freeCanvas();
			if (saved && free.x + free.width >= host.size().width) {
				view.setView(saved);
				setWholeMapZoom(saved.zoom);
				anchorNames();
				return;
			}
			const named = withNames(frame, (box) => {
				const fit = view.targetFor(box, framingPadding)?.zoom;
				return fit === undefined ? undefined : Math.min(view.framedZoom, fit);
			});
			view.centreOn(named.frame, named.zoom);
			wholeMapZoom = view.framedZoom;
			// Reset refits the camera, so it also refits the names' anchor.
			anchorNames();
			return;
		}
		// A composed drawing resets to its initial frame: its packet's own fit, with no name-fit
		// pass, so the screen-fixed labels keep the map space the packet evaluated.
		if (host.composed() && frame) {
			const camera = view.fitTo(frame, framingPadding, host.composedCap());
			if (camera) setWholeMapZoom(camera.zoom);
			return;
		}
		view.centreOn(bounds);
	}

	return {
		get wholeMapZoom() {
			return wholeMapZoom;
		},
		get framedKey() {
			return framedKey;
		},
		get fittingNames() {
			return fittingNames;
		},
		get nameAnchor() {
			return nameAnchor;
		},
		get isolateTarget() {
			return isolateTarget;
		},
		clearIsolateTarget() {
			isolateTarget = undefined;
		},
		/** Keeps every fit clear of the floating controls. */
		applyInsets() {
			const box = host.freeCanvas();
			const { width, height } = host.size();
			panZoom.now.setInsets(
				box.y,
				height - (box.y + box.height),
				box.x,
				width - (box.x + box.width)
			);
		},
		followSize,
		follow,
		followSelection,
		goTo,
		reset
	};
}
