/**
 * Canvas 2D lab-parity pan/zoom/camera host factory for the mapping view.
 * Mirrors wobble-map-lab's world-center camera math and gestures while exposing
 * the PanZoom contract consumed by map-toolbar.svelte and toolbar-zoom.svelte.ts.
 */
import { untrack } from 'svelte';
import { referenceFromCamera } from '../map-view-model.ts';
import type { MapInsets, ViewportSize } from '../renderer/types.ts';
import type { CameraState } from '../solver/types.ts';
import {
	resolveIsolateReturn,
	type IsolateReturnResolution,
	type IsolateReturnSnapshot
} from './isolate-return.ts';

export const GLIDE_DURATION_MS = 460;
export const DEFAULT_FREE_ASPECT = 1.75;
export const DRAG_THRESHOLD_SQ = 16;

const MIN_ZOOM_FLOOR = 0.16;
const MAX_ZOOM = 6;
const MAX_FIT_ZOOM = 1.75;
const MIN_FIT_SPAN = 120;
const WHEEL_ZOOM_SENSITIVITY = 0.0015;
const ZOOM_STEP_FACTOR = 1.3;
const WHEEL_DELTA_LINE = typeof WheelEvent !== 'undefined' ? WheelEvent.DOM_DELTA_LINE : 1;
const WHEEL_DELTA_PAGE = typeof WheelEvent !== 'undefined' ? WheelEvent.DOM_DELTA_PAGE : 2;

export type MapBounds = [number, number, number, number];

export interface FitOptions {
	animate?: boolean;
	reducedMotion?: boolean;
	setFramed?: boolean;
	durationMs?: number;
}

export interface GlideOptions {
	animate?: boolean;
	reducedMotion?: boolean;
	fitted?: boolean;
	durationMs?: number;
}

export interface CenterOptions {
	minZoom?: number;
	animate?: boolean;
	reducedMotion?: boolean;
	durationMs?: number;
	/** Only move the camera when the target point lies outside the drawable area. */
	onlyIfOutside?: boolean;
}

export interface IsolateRestoreResult {
	exact: boolean;
	camera: CameraState;
	framedZoom: number;
}

function clamp(value: number, low: number, high: number): number {
	return Math.max(low, Math.min(high, value));
}

function easeOutCubic(raw: number): number {
	const f = 1 - clamp(raw, 0, 1);
	return 1 - f * f * f;
}

function avoidNegativeZero(value: number): number {
	return value === 0 ? 0 : value;
}

/** Matches ArchivalMapRenderer.drawingArea exactly. */
export function computeDrawingArea(viewport: ViewportSize, insets?: Partial<MapInsets>) {
	const leftInset = Math.max(0, insets?.left ?? 0);
	const rightInset = Math.max(0, insets?.right ?? 0);
	const topInset = Math.max(0, insets?.top ?? 0);
	const bottomInset = Math.max(0, insets?.bottom ?? 0);
	const clampedLeft = Math.min(leftInset, Math.max(0, viewport.cssWidth - 1));
	const clampedRight = Math.min(rightInset, Math.max(0, viewport.cssWidth - 1 - clampedLeft));
	const clampedTop = Math.min(topInset, Math.max(0, viewport.cssHeight - 1));
	const clampedBottom = Math.min(bottomInset, Math.max(0, viewport.cssHeight - 1 - clampedTop));
	const width = viewport.cssWidth - clampedLeft - clampedRight;
	const height = viewport.cssHeight - clampedTop - clampedBottom;
	const basePadX = Math.min(width * 0.2, Math.max(46, viewport.cssWidth * 0.055));
	const basePadY = Math.min(80, height * 0.2);
	const padLeft = basePadX + clampedLeft;
	const padRight = basePadX + clampedRight;
	const padTop = clampedTop > 0 ? Math.max(basePadY, clampedTop + 16) : basePadY;
	const padBottom = clampedBottom > 0 ? Math.max(basePadY, clampedBottom + 16) : basePadY;
	const availW = Math.max(1, width - 2 * basePadX);
	const availH = Math.max(1, viewport.cssHeight - padTop - padBottom);
	return { availW, availH, padLeft, padRight, padTop, padBottom };
}

/**
 * Computes the solver free-layout aspect ratio from the drawable area, rounded to the
 * nearest 0.25 and clamped to [0.5, 3]. Falls back to 1.75 for invalid viewports.
 */
export function computeFreeAspect(viewport: ViewportSize, insets?: Partial<MapInsets>): number {
	if (
		!Number.isFinite(viewport.cssWidth) ||
		!Number.isFinite(viewport.cssHeight) ||
		viewport.cssWidth <= 0 ||
		viewport.cssHeight <= 0
	) {
		return DEFAULT_FREE_ASPECT;
	}
	const { availW, availH } = computeDrawingArea(viewport, insets);
	const ratio = availW / Math.max(1, availH);
	if (!Number.isFinite(ratio) || ratio <= 0) return DEFAULT_FREE_ASPECT;
	return clamp(Math.round(4 * ratio) / 4, 0.5, 3);
}

/** Matches ArchivalMapRenderer.fitBounds exactly. */
export function computeFit(
	bounds: MapBounds,
	viewport: ViewportSize,
	insets?: Partial<MapInsets>
): CameraState {
	const [minX, minY, maxX, maxY] = bounds;
	const bw = Math.max(MIN_FIT_SPAN, maxX - minX);
	const bh = Math.max(MIN_FIT_SPAN, maxY - minY);
	const { availW, availH, padLeft, padRight, padTop, padBottom } = computeDrawingArea(
		viewport,
		insets
	);
	const zoom = Math.min(availW / bw, availH / bh, MAX_FIT_ZOOM);
	const shiftScreenX = (padLeft - padRight) * 0.5;
	return {
		x: (minX + maxX) * 0.5 - shiftScreenX / zoom,
		y: (minY + maxY) * 0.5 - ((padTop - padBottom) * 0.5) / zoom,
		zoom
	};
}

export function createLabCamera(initial?: Partial<CameraState>) {
	let camera = $state<CameraState>({
		x: initial?.x ?? 0,
		y: initial?.y ?? 0,
		zoom: initial?.zoom ?? 1
	});
	let framedZoom = $state(initial?.zoom ?? 1);
	let isFitted = $state(false);
	let isPanning = $state(false);
	let rafHandle = $state<number | undefined>(undefined);
	let revision = $state(0);
	let announcedZoom = $state<number | undefined>(undefined);

	let dragStart:
		| {
				pointerId: number;
				startX: number;
				startY: number;
				camX: number;
				camY: number;
				surface: HTMLElement | null;
				moved: boolean;
		  }
		| undefined;
	let didDrag = false;
	let isolateSnapshot: IsolateReturnSnapshot | undefined;
	let isolateWasFitted = false;

	function minZoom(): number {
		return Math.min(MIN_ZOOM_FLOOR, framedZoom * 0.8, camera.zoom);
	}

	function clampZoom(nextZoom: number): number {
		return clamp(nextZoom, minZoom(), MAX_ZOOM);
	}

	function cancelAnimation(): void {
		// Commands can run inside rendering effects; reading revision/RAF here must not
		// subscribe the effect to its own writes and cancel a pending glide.
		untrack(() => {
			revision += 1;
			if (rafHandle !== undefined && typeof cancelAnimationFrame === 'function') {
				cancelAnimationFrame(rafHandle);
			}
			rafHandle = undefined;
		});
	}

	function announceZoomLevel(): void {
		if (framedZoom <= 0 || !Number.isFinite(framedZoom)) return;
		announcedZoom = Math.round((camera.zoom / framedZoom) * 100);
	}

	function applyZoomCentered(nextZoom: number): void {
		cancelAnimation();
		const clamped = clampZoom(nextZoom);
		if (clamped === camera.zoom) return;
		camera = { x: camera.x, y: camera.y, zoom: clamped };
		isFitted = false;
	}

	function glideTo(target: CameraState, options?: GlideOptions): void {
		cancelAnimation();
		if (options?.fitted !== undefined) {
			isFitted = options.fitted;
		}
		const durationMs = options?.durationMs ?? GLIDE_DURATION_MS;
		const shouldSnap =
			options?.animate === false ||
			options?.reducedMotion === true ||
			durationMs <= 0 ||
			typeof requestAnimationFrame !== 'function';
		if (shouldSnap) {
			camera = { x: target.x, y: target.y, zoom: target.zoom };
			return;
		}

		const start: CameraState = { x: camera.x, y: camera.y, zoom: camera.zoom };
		const goal: CameraState = { x: target.x, y: target.y, zoom: target.zoom };
		const startMs = performance.now();

		const step = (now: number) => {
			const raw = (now - startMs) / durationMs;
			if (raw >= 1) {
				camera = { x: goal.x, y: goal.y, zoom: goal.zoom };
				rafHandle = undefined;
				return;
			}
			const ease = easeOutCubic(raw);
			camera = {
				x: start.x + (goal.x - start.x) * ease,
				y: start.y + (goal.y - start.y) * ease,
				zoom: start.zoom + (goal.zoom - start.zoom) * ease
			};
			rafHandle = requestAnimationFrame(step);
		};

		rafHandle = requestAnimationFrame(step);
	}

	function fitToBounds(
		bounds: MapBounds,
		viewport: ViewportSize,
		insets?: Partial<MapInsets>,
		options?: FitOptions
	): CameraState {
		const target = computeFit(bounds, viewport, insets);
		if (options?.setFramed !== false) {
			framedZoom = target.zoom;
		}
		glideTo(target, {
			animate: options?.animate,
			reducedMotion: options?.reducedMotion,
			fitted: true,
			durationMs: options?.durationMs
		});
		return target;
	}

	function handleWheel(event: WheelEvent, rect: DOMRect): void {
		event.preventDefault();
		if (dragStart !== undefined) return;
		cancelAnimation();
		if (rect.width <= 0 || rect.height <= 0) return;

		const sx = event.clientX - rect.left;
		const sy = event.clientY - rect.top;
		const wxBefore = (sx - rect.width * 0.5) / camera.zoom + camera.x;
		const wyBefore = (sy - rect.height * 0.5) / camera.zoom + camera.y;

		const deltaMultiplier =
			event.deltaMode === WHEEL_DELTA_LINE
				? 16
				: event.deltaMode === WHEEL_DELTA_PAGE
					? rect.height
					: 1;
		const factor = Math.exp(-event.deltaY * deltaMultiplier * WHEEL_ZOOM_SENSITIVITY);
		const nextZoom = clampZoom(camera.zoom * factor);
		if (nextZoom === camera.zoom) return;

		camera = {
			x: wxBefore - (sx - rect.width * 0.5) / nextZoom,
			y: wyBefore - (sy - rect.height * 0.5) / nextZoom,
			zoom: nextZoom
		};
		isFitted = false;
	}

	function startPan(event: PointerEvent): void {
		if (event.pointerType !== 'touch' && event.button !== 0) return;
		if (dragStart !== undefined) return;
		cancelAnimation();

		if (typeof event.preventDefault === 'function') {
			event.preventDefault();
		}
		didDrag = false;
		dragStart = {
			pointerId: event.pointerId,
			startX: event.clientX,
			startY: event.clientY,
			camX: camera.x,
			camY: camera.y,
			surface: (event.currentTarget as HTMLElement | null) ?? null,
			moved: false
		};
		attachWindowPanListeners();
	}

	function movePan(event: PointerEvent): void {
		if (dragStart?.pointerId !== event.pointerId) return;
		if (
			event.pointerType === 'mouse' &&
			typeof event.buttons === 'number' &&
			(event.buttons & 1) === 0
		) {
			endPan(event);
			return;
		}

		const dx = event.clientX - dragStart.startX;
		const dy = event.clientY - dragStart.startY;
		if (!dragStart.moved && dx * dx + dy * dy <= DRAG_THRESHOLD_SQ) return;

		if (!dragStart.moved) {
			dragStart.moved = true;
			isPanning = true;
			if (dragStart.surface && typeof dragStart.surface.setPointerCapture === 'function') {
				dragStart.surface.setPointerCapture(event.pointerId);
			}
		}

		camera = {
			x: dragStart.camX - dx / camera.zoom,
			y: dragStart.camY - dy / camera.zoom,
			zoom: camera.zoom
		};
		isFitted = false;
	}

	let windowListenersAttached = false;
	function handleWindowPointerUp(event: PointerEvent): void {
		endPan(event);
	}
	function handleWindowBlur(): void {
		if (dragStart === undefined) return;
		const active = dragStart;
		dragStart = undefined;
		isPanning = false;
		detachWindowPanListeners();
		if (
			active.moved &&
			active.surface &&
			typeof active.surface.hasPointerCapture === 'function' &&
			active.surface.hasPointerCapture(active.pointerId) &&
			typeof active.surface.releasePointerCapture === 'function'
		) {
			active.surface.releasePointerCapture(active.pointerId);
		}
	}
	function attachWindowPanListeners(): void {
		if (windowListenersAttached || typeof window === 'undefined') return;
		windowListenersAttached = true;
		window.addEventListener('pointerup', handleWindowPointerUp);
		window.addEventListener('pointercancel', handleWindowPointerUp);
		window.addEventListener('blur', handleWindowBlur);
	}
	function detachWindowPanListeners(): void {
		if (!windowListenersAttached || typeof window === 'undefined') return;
		windowListenersAttached = false;
		window.removeEventListener('pointerup', handleWindowPointerUp);
		window.removeEventListener('pointercancel', handleWindowPointerUp);
		window.removeEventListener('blur', handleWindowBlur);
	}

	function endPan(event: PointerEvent): void {
		if (dragStart?.pointerId !== event.pointerId) return;

		const active = dragStart;
		dragStart = undefined;
		isPanning = false;
		detachWindowPanListeners();
		if (active.moved) {
			didDrag = true;
			if (
				active.surface &&
				typeof active.surface.hasPointerCapture === 'function' &&
				active.surface.hasPointerCapture(event.pointerId) &&
				typeof active.surface.releasePointerCapture === 'function'
			) {
				active.surface.releasePointerCapture(event.pointerId);
			}
		}
	}

	/**
	 * `lostpointercapture` bubbles, and a touch drag starts with implicit capture on
	 * the element under the finger. Only the surface this gesture captured may end it.
	 */
	function endCapture(event: PointerEvent): void {
		if (!dragStart?.moved || event.target !== dragStart.surface) return;
		endPan(event);
	}

	function consumeDidDrag(): boolean {
		const value = didDrag;
		didDrag = false;
		return value;
	}

	function zoomIn(): void {
		applyZoomCentered(camera.zoom * ZOOM_STEP_FACTOR);
		announceZoomLevel();
	}

	function zoomOut(): void {
		applyZoomCentered(camera.zoom / ZOOM_STEP_FACTOR);
		announceZoomLevel();
	}

	function zoomToPercent(percent: number): void {
		if (!Number.isFinite(percent)) return;
		applyZoomCentered((framedZoom * percent) / 100);
		announceZoomLevel();
	}

	function panBy(dx: number, dy: number): void {
		cancelAnimation();
		camera = {
			x: camera.x - dx / camera.zoom,
			y: camera.y - dy / camera.zoom,
			zoom: camera.zoom
		};
		isFitted = false;
	}

	function resetView(): void {
		cancelAnimation();
		camera = { x: 0, y: 0, zoom: 1 };
		framedZoom = 1;
		isFitted = false;
	}

	/**
	 * Refits immediately when the view is still fitted; leaves manual pan/zoom untouched.
	 */
	function handleResize(
		bounds: MapBounds,
		viewport: ViewportSize,
		insets?: Partial<MapInsets>
	): boolean {
		if (!isFitted) return false;
		fitToBounds(bounds, viewport, insets, { animate: false, setFramed: true });
		return true;
	}

	function captureIsolateReturn(key: string, viewport: ViewportSize): IsolateReturnSnapshot {
		const layout = { width: viewport.cssWidth, height: viewport.cssHeight };
		const encodedCamera = {
			zoom: camera.zoom,
			panX: avoidNegativeZero(-camera.x * camera.zoom),
			panY: avoidNegativeZero(-camera.y * camera.zoom)
		};
		const snapshot: IsolateReturnSnapshot = {
			key,
			camera: encodedCamera,
			framedZoom,
			width: layout.width,
			height: layout.height,
			layout,
			reference: referenceFromCamera({ camera: encodedCamera, layout, live: layout }),
			referenceFramedZoom: referenceFromCamera({
				camera: { zoom: framedZoom, panX: 0, panY: 0 },
				layout,
				live: layout
			}).zoom
		};
		isolateSnapshot = snapshot;
		isolateWasFitted = isFitted;
		return snapshot;
	}

	function restoreIsolateReturn(
		key: string,
		viewport: ViewportSize,
		bounds: MapBounds,
		insets?: Partial<MapInsets>,
		reducedMotion = false
	): IsolateRestoreResult | undefined {
		const saved = isolateSnapshot;
		const savedWasFitted = isolateWasFitted;
		isolateSnapshot = undefined;
		isolateWasFitted = false;

		const resolved: IsolateReturnResolution | undefined = resolveIsolateReturn(saved, {
			key,
			width: viewport.cssWidth,
			height: viewport.cssHeight,
			layout: saved?.layout ?? { width: viewport.cssWidth, height: viewport.cssHeight }
		});
		if (!resolved) {
			fitToBounds(bounds, viewport, insets, {
				animate: !reducedMotion,
				reducedMotion,
				setFramed: true
			});
			return undefined;
		}

		framedZoom = resolved.framedZoom;
		const target: CameraState = {
			x: avoidNegativeZero(-resolved.camera.panX / resolved.camera.zoom),
			y: avoidNegativeZero(-resolved.camera.panY / resolved.camera.zoom),
			zoom: resolved.camera.zoom
		};
		glideTo(target, {
			animate: !reducedMotion,
			reducedMotion,
			fitted: savedWasFitted
		});
		return {
			exact: resolved.exact,
			camera: target,
			framedZoom: resolved.framedZoom
		};
	}

	function centerOnWorld(
		wx: number,
		wy: number,
		viewport: ViewportSize,
		insets?: Partial<MapInsets>,
		options?: CenterOptions
	): void {
		const { padLeft, padRight, padTop, padBottom } = computeDrawingArea(viewport, insets);
		if (options?.onlyIfOutside) {
			const sx = (wx - camera.x) * camera.zoom + viewport.cssWidth * 0.5;
			const sy = (wy - camera.y) * camera.zoom + viewport.cssHeight * 0.5;
			const inside =
				sx >= padLeft &&
				sx <= viewport.cssWidth - padRight &&
				sy >= padTop &&
				sy <= viewport.cssHeight - padBottom;
			if (inside) return;
		}
		const targetZoom =
			options?.minZoom !== undefined
				? clamp(Math.max(camera.zoom, options.minZoom), minZoom(), MAX_ZOOM)
				: camera.zoom;
		const shiftScreenX = (padLeft - padRight) * 0.5;
		const shiftScreenY = (padTop - padBottom) * 0.5;
		const target: CameraState = {
			x: wx - shiftScreenX / targetZoom,
			y: wy - shiftScreenY / targetZoom,
			zoom: targetZoom
		};
		glideTo(target, {
			animate: options?.animate,
			reducedMotion: options?.reducedMotion,
			fitted: false,
			durationMs: options?.durationMs
		});
	}

	function dispose(): void {
		cancelAnimation();
		dragStart = undefined;
		isPanning = false;
	}

	return {
		get x() {
			return camera.x;
		},
		get y() {
			return camera.y;
		},
		get zoom() {
			return camera.zoom;
		},
		get camera(): CameraState {
			return camera;
		},
		get framedZoom() {
			return framedZoom;
		},
		set framedZoom(value: number) {
			framedZoom = value;
		},
		get panX() {
			return avoidNegativeZero(-camera.x * camera.zoom);
		},
		get panY() {
			return avoidNegativeZero(-camera.y * camera.zoom);
		},
		get isFitted() {
			return isFitted;
		},
		get isPanning() {
			return isPanning;
		},
		get animating() {
			return rafHandle !== undefined;
		},
		get revision() {
			return revision;
		},
		get announcedZoom() {
			return announcedZoom;
		},
		get didDrag() {
			return didDrag;
		},
		consumeDidDrag,
		computeFreeAspect,
		computeFit,
		fitToBounds,
		glideTo,
		handleWheel,
		startPan,
		movePan,
		endPan,
		endCapture,
		zoomIn,
		zoomOut,
		zoomToPercent,
		panBy,
		resetView,
		announceZoomLevel,
		handleResize,
		captureIsolateReturn,
		restoreIsolateReturn,
		centerOnWorld,
		dispose
	};
}

export type LabCamera = ReturnType<typeof createLabCamera>;
