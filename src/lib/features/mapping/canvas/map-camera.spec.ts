// @module-tag mapping
import { afterEach, describe, expect, it, vi } from 'vitest';
import { ArchivalMapRenderer } from '../renderer/archival-canvas.ts';
import type { MapInsets, ViewportSize } from '../renderer/types.ts';
import {
	computeFit,
	computeFreeAspect,
	createLabCamera,
	DEFAULT_FREE_ASPECT,
	GLIDE_DURATION_MS
} from './map-camera.svelte.ts';

afterEach(() => {
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
});

const viewport: ViewportSize = { cssWidth: 1200, cssHeight: 800, dpr: 2 };
const sampleBounds: [number, number, number, number] = [-400, -250, 500, 350];

function makeRect(width = 1200, height = 800, left = 0, top = 0): DOMRect {
	return {
		left,
		top,
		right: left + width,
		bottom: top + height,
		width,
		height,
		x: left,
		y: top,
		toJSON: () => ({})
	};
}

function makeSurface() {
	let captured: number | undefined;
	return {
		addEventListener: vi.fn(),
		removeEventListener: vi.fn(),
		dispatchEvent: vi.fn(() => true),
		setPointerCapture: vi.fn((id: number) => {
			captured = id;
		}),
		hasPointerCapture: vi.fn((id: number) => captured === id),
		releasePointerCapture: vi.fn((id: number) => {
			if (captured === id) captured = undefined;
		})
	};
}

function makePointer(
	clientX: number,
	clientY: number,
	extra: Partial<PointerEvent> & { currentTarget?: unknown; target?: unknown } = {}
): PointerEvent {
	return {
		pointerId: 1,
		pointerType: 'mouse',
		button: 0,
		clientX,
		clientY,
		preventDefault: vi.fn(),
		...extra
	} as unknown as PointerEvent;
}

function makeWheel(clientX: number, clientY: number, deltaY: number, deltaMode = 0): WheelEvent {
	return {
		clientX,
		clientY,
		deltaY,
		deltaMode,
		preventDefault: vi.fn()
	} as unknown as WheelEvent;
}

function installFakeRaf() {
	let now = 0;
	let nextId = 1;
	const queue = new Map<number, FrameRequestCallback>();
	vi.spyOn(performance, 'now').mockImplementation(() => now);
	vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
		const id = nextId++;
		queue.set(id, cb);
		return id;
	});
	vi.stubGlobal('cancelAnimationFrame', (id: number) => {
		queue.delete(id);
	});
	return {
		advance(ms: number) {
			now += ms;
			const pending = [...queue.entries()];
			queue.clear();
			for (const [, cb] of pending) cb(now);
		}
	};
}

describe('computeFreeAspect', () => {
	it('rounds the drawable aspect ratio to the nearest 0.25', () => {
		const vp: ViewportSize = { cssWidth: 1000, cssHeight: 600, dpr: 1 };
		const aspect = computeFreeAspect(vp);
		// availW = 1000 - 2 * 55 = 890, availH = 600 - 2 * 80 = 440 -> ratio 2.0227 -> 2.0
		expect(aspect).toBe(2);
		expect(aspect * 4).toBe(Math.round(aspect * 4));
	});

	it('clamps extreme ratios to [0.5, 3]', () => {
		expect(computeFreeAspect({ cssWidth: 3000, cssHeight: 400, dpr: 1 })).toBe(3);
		expect(computeFreeAspect({ cssWidth: 300, cssHeight: 2000, dpr: 1 })).toBe(0.5);
	});

	it('accounts for panel insets in the drawable area', () => {
		const full = computeFreeAspect({ cssWidth: 1200, cssHeight: 800, dpr: 1 });
		const withPanel = computeFreeAspect({ cssWidth: 1200, cssHeight: 800, dpr: 1 }, { right: 400 });
		expect(withPanel).toBeLessThan(full);
	});

	it('falls back to 1.75 for degenerate or non-finite viewports', () => {
		expect(computeFreeAspect({ cssWidth: 0, cssHeight: 800, dpr: 1 })).toBe(DEFAULT_FREE_ASPECT);
		expect(computeFreeAspect({ cssWidth: 800, cssHeight: 0, dpr: 1 })).toBe(DEFAULT_FREE_ASPECT);
		expect(computeFreeAspect({ cssWidth: Number.NaN, cssHeight: 800, dpr: 1 })).toBe(1.75);
	});
});

describe('fitToBounds', () => {
	it('matches ArchivalMapRenderer.fitBounds exactly and sets framedZoom and isFitted', () => {
		const renderer = new ArchivalMapRenderer();
		const insets: Partial<MapInsets> = { top: 64, right: 308, bottom: 24, left: 16 };
		const expected = renderer.fitBounds(sampleBounds, viewport, insets);

		const cam = createLabCamera();
		const result = cam.fitToBounds(sampleBounds, viewport, insets, { animate: false });

		expect(result).toEqual(expected);
		expect(cam.x).toBe(expected.x);
		expect(cam.y).toBe(expected.y);
		expect(cam.zoom).toBe(expected.zoom);
		expect(cam.framedZoom).toBe(expected.zoom);
		expect(cam.isFitted).toBe(true);
		expect(cam.animating).toBe(false);
		expect(computeFit(sampleBounds, viewport, insets)).toEqual(expected);
	});

	it('preserves framedZoom when setFramed is false', () => {
		const cam = createLabCamera();
		cam.framedZoom = 0.75;
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false, setFramed: false });
		expect(cam.framedZoom).toBe(0.75);
		expect(cam.isFitted).toBe(true);
	});

	it('glides over 460ms with cubic ease-out and snaps when reducedMotion is true', () => {
		const raf = installFakeRaf();
		const cam = createLabCamera({ x: 0, y: 0, zoom: 1 });
		const target = computeFit(sampleBounds, viewport);

		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: true });
		expect(cam.animating).toBe(true);
		expect(cam.isFitted).toBe(true);

		raf.advance(GLIDE_DURATION_MS / 2);
		expect(cam.animating).toBe(true);
		expect(cam.x).not.toBe(0);
		expect(cam.x).not.toBe(target.x);

		raf.advance(GLIDE_DURATION_MS / 2);
		expect(cam.animating).toBe(false);
		expect(cam.x).toBe(target.x);
		expect(cam.y).toBe(target.y);
		expect(cam.zoom).toBe(target.zoom);

		cam.fitToBounds([0, 0, 200, 200], viewport, undefined, {
			animate: true,
			reducedMotion: true
		});
		expect(cam.animating).toBe(false);
		expect(cam.camera).toEqual(computeFit([0, 0, 200, 200], viewport));
	});
});

describe('handleWheel', () => {
	it('keeps the cursor world point anchored and marks isFitted false', () => {
		const cam = createLabCamera();
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false });
		expect(cam.isFitted).toBe(true);

		const rect = makeRect(viewport.cssWidth, viewport.cssHeight, 20, 40);
		const clientX = 320;
		const clientY = 260;
		const sx = clientX - rect.left;
		const sy = clientY - rect.top;
		const wxBefore = (sx - rect.width * 0.5) / cam.zoom + cam.x;
		const wyBefore = (sy - rect.height * 0.5) / cam.zoom + cam.y;

		const event = makeWheel(clientX, clientY, -180);
		cam.handleWheel(event, rect);

		expect(event.preventDefault).toHaveBeenCalledOnce();
		expect(cam.isFitted).toBe(false);
		expect(cam.announcedZoom).toBeUndefined();

		const wxAfter = (sx - rect.width * 0.5) / cam.zoom + cam.x;
		const wyAfter = (sy - rect.height * 0.5) / cam.zoom + cam.y;
		expect(wxAfter).toBeCloseTo(wxBefore, 6);
		expect(wyAfter).toBeCloseTo(wyBefore, 6);
	});

	it('respects deltaMode line scaling and zoom bounds', () => {
		const cam = createLabCamera({ x: 0, y: 0, zoom: 1 });
		cam.framedZoom = 1;
		const rect = makeRect(1000, 800);

		cam.handleWheel(makeWheel(500, 400, -10, 1), rect);
		expect(cam.zoom).toBeCloseTo(Math.exp(10 * 16 * 0.0015), 6);

		cam.handleWheel(makeWheel(500, 400, -50000), rect);
		expect(cam.zoom).toBe(6);

		cam.handleWheel(makeWheel(500, 400, 50000), rect);
		expect(cam.zoom).toBeCloseTo(0.16, 6);
	});

	it('allows zooming below 0.16 when a large scene fits below 0.16', () => {
		const cam = createLabCamera({ x: 0, y: 0, zoom: 0.1 });
		cam.framedZoom = 0.1;
		cam.handleWheel(makeWheel(500, 400, 50000), makeRect(1000, 800));
		expect(cam.zoom).toBeCloseTo(0.08, 6);
	});
});

describe('pointer pan', () => {
	it('ignores movement up to 4px without capturing or setting didDrag', () => {
		const surface = makeSurface();
		const cam = createLabCamera({ x: 10, y: 20, zoom: 2 });
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false });
		const fitted = { ...cam.camera };

		cam.startPan(makePointer(100, 100, { currentTarget: surface }));
		cam.movePan(makePointer(104, 100, { currentTarget: surface }));
		expect(surface.setPointerCapture).not.toHaveBeenCalled();
		expect(cam.isPanning).toBe(false);
		expect(cam.isFitted).toBe(true);
		expect(cam.camera).toEqual(fitted);

		cam.endPan(makePointer(104, 100, { currentTarget: surface }));
		expect(cam.consumeDidDrag()).toBe(false);
	});

	it('pans after moving past 4px, captures once, and consumes didDrag once', () => {
		const surface = makeSurface();
		const cam = createLabCamera({ x: 10, y: 20, zoom: 2 });

		cam.startPan(makePointer(100, 100, { currentTarget: surface }));
		cam.movePan(makePointer(105, 100, { currentTarget: surface }));
		expect(surface.setPointerCapture).toHaveBeenCalledOnce();
		expect(surface.setPointerCapture).toHaveBeenCalledWith(1);
		expect(cam.isPanning).toBe(true);
		expect(cam.isFitted).toBe(false);
		expect(cam.x).toBeCloseTo(10 - 5 / 2, 6);
		expect(cam.y).toBeCloseTo(20, 6);

		cam.movePan(makePointer(120, 80, { currentTarget: surface }));
		expect(surface.setPointerCapture).toHaveBeenCalledOnce();
		expect(cam.x).toBeCloseTo(10 - 20 / 2, 6);
		expect(cam.y).toBeCloseTo(20 + 20 / 2, 6);

		cam.endPan(makePointer(120, 80, { currentTarget: surface }));
		expect(cam.isPanning).toBe(false);
		expect(surface.releasePointerCapture).toHaveBeenCalledWith(1);
		expect(cam.consumeDidDrag()).toBe(true);
		expect(cam.consumeDidDrag()).toBe(false);
	});

	it('supports touch pan and ignores bubbled lostpointercapture from child targets', () => {
		const surface = makeSurface();
		const child = makeSurface();
		const cam = createLabCamera({ x: 0, y: 0, zoom: 1 });

		cam.startPan(makePointer(50, 50, { pointerType: 'touch', currentTarget: surface }));
		cam.movePan(makePointer(70, 50, { pointerType: 'touch', currentTarget: surface }));
		expect(cam.isPanning).toBe(true);

		cam.endCapture(makePointer(70, 50, { pointerType: 'touch', target: child }));
		expect(cam.isPanning).toBe(true);

		cam.movePan(makePointer(90, 50, { pointerType: 'touch', currentTarget: surface }));
		expect(cam.x).toBeCloseTo(-40, 6);

		cam.endCapture(makePointer(90, 50, { pointerType: 'touch', target: surface }));
		expect(cam.isPanning).toBe(false);
		expect(cam.consumeDidDrag()).toBe(true);
	});

	it('ignores secondary mouse buttons', () => {
		const surface = makeSurface();
		const cam = createLabCamera({ x: 0, y: 0, zoom: 1 });
		cam.startPan(makePointer(0, 0, { button: 2, currentTarget: surface }));
		cam.movePan(makePointer(50, 50, { button: 2, currentTarget: surface }));
		expect(cam.isPanning).toBe(false);
		expect(cam.x).toBe(0);
	});
});

describe('handleResize', () => {
	it('refits immediately when isFitted is true', () => {
		const cam = createLabCamera();
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false });
		const resizedViewport: ViewportSize = { cssWidth: 900, cssHeight: 600, dpr: 2 };
		const expected = computeFit(sampleBounds, resizedViewport);

		expect(cam.handleResize(sampleBounds, resizedViewport)).toBe(true);
		expect(cam.camera).toEqual(expected);
		expect(cam.framedZoom).toBe(expected.zoom);
		expect(cam.isFitted).toBe(true);
	});

	it('keeps the camera put after manual pan or zoom', () => {
		const cam = createLabCamera();
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false });
		const initialFramedZoom = cam.framedZoom;
		cam.panBy(60, -40);
		const manualCamera = { ...cam.camera };

		expect(cam.handleResize(sampleBounds, { cssWidth: 800, cssHeight: 500, dpr: 1 })).toBe(false);
		expect(cam.camera).toEqual(manualCamera);
		expect(cam.framedZoom).toBe(initialFramedZoom);
		expect(cam.isFitted).toBe(false);
	});
});

describe('toolbar PanZoom controls', () => {
	it('zoomToPercent, zoomIn, zoomOut, and panBy update zoom, announcedZoom, panX/panY, and isFitted', () => {
		const cam = createLabCamera();
		cam.framedZoom = 0.6;
		cam.fitToBounds(sampleBounds, viewport, undefined, { animate: false, setFramed: false });
		expect(cam.isFitted).toBe(true);

		cam.zoomToPercent(150);
		expect(cam.zoom).toBeCloseTo(0.9, 6);
		expect(cam.announcedZoom).toBe(150);
		expect(cam.isFitted).toBe(false);

		cam.zoomIn();
		expect(cam.zoom).toBeCloseTo(0.9 * 1.3, 6);
		expect(cam.announcedZoom).toBe(Math.round((cam.zoom / 0.6) * 100));

		const afterIn = cam.zoom;
		cam.zoomOut();
		expect(cam.zoom).toBeCloseTo(afterIn / 1.3, 6);
		expect(cam.announcedZoom).toBe(Math.round((cam.zoom / 0.6) * 100));

		const beforeX = cam.x;
		const beforeY = cam.y;
		cam.panBy(45, -30);
		expect(cam.x).toBeCloseTo(beforeX - 45 / cam.zoom, 6);
		expect(cam.y).toBeCloseTo(beforeY + 30 / cam.zoom, 6);
		expect(cam.panX).toBeCloseTo(-cam.x * cam.zoom, 6);
		expect(cam.panY).toBeCloseTo(-cam.y * cam.zoom, 6);
	});
});

describe('Isolate return snapshot', () => {
	it('restores exact camera and framedZoom on unchanged key and viewport', () => {
		const cam = createLabCamera();
		cam.framedZoom = 0.8;
		cam.glideTo({ x: 120, y: -45, zoom: 1.6 }, { animate: false, fitted: false });
		cam.captureIsolateReturn('ws-1|free|1', viewport);

		cam.glideTo({ x: 0, y: 0, zoom: 2.5 }, { animate: false, fitted: true });
		cam.framedZoom = 2.5;

		const restored = cam.restoreIsolateReturn(
			'ws-1|free|1',
			viewport,
			sampleBounds,
			undefined,
			true
		);
		expect(restored?.exact).toBe(true);
		expect(cam.x).toBeCloseTo(120, 6);
		expect(cam.y).toBeCloseTo(-45, 6);
		expect(cam.zoom).toBeCloseTo(1.6, 6);
		expect(cam.framedZoom).toBeCloseTo(0.8, 6);
		expect(cam.isFitted).toBe(false);
	});

	it('scales zoom proportionally while preserving world center after resize', () => {
		const cam = createLabCamera();
		cam.framedZoom = 1;
		cam.glideTo({ x: 80, y: -25, zoom: 1.5 }, { animate: false, fitted: false });
		cam.captureIsolateReturn('ws-1|free|1', { cssWidth: 1000, cssHeight: 600, dpr: 1 });

		const restored = cam.restoreIsolateReturn(
			'ws-1|free|1',
			{ cssWidth: 800, cssHeight: 480, dpr: 1 },
			sampleBounds,
			undefined,
			true
		);
		expect(restored?.exact).toBe(false);
		expect(cam.zoom).toBeCloseTo(1.5 * 0.8, 6);
		expect(cam.framedZoom).toBeCloseTo(0.8, 6);
		expect(cam.x).toBeCloseTo(80, 6);
		expect(cam.y).toBeCloseTo(-25, 6);
	});

	it('falls back to fitToBounds when the base scene key changed', () => {
		const cam = createLabCamera();
		cam.glideTo({ x: 200, y: 100, zoom: 2 }, { animate: false, fitted: false });
		cam.captureIsolateReturn('ws-1|free|1', viewport);

		const restored = cam.restoreIsolateReturn(
			'ws-1|grouped|2',
			viewport,
			sampleBounds,
			undefined,
			true
		);
		const expectedFit = computeFit(sampleBounds, viewport);
		expect(restored).toBeUndefined();
		expect(cam.camera).toEqual(expectedFit);
		expect(cam.framedZoom).toBe(expectedFit.zoom);
		expect(cam.isFitted).toBe(true);
	});
});

describe('centerOnWorld', () => {
	it('centers a world point in the drawable area beside an open dossier card', () => {
		const cam = createLabCamera({ x: 0, y: 0, zoom: 1 });
		const insets: Partial<MapInsets> = { right: 308 };

		cam.centerOnWorld(100, 50, viewport, insets, { animate: false });

		expect(cam.x).toBeCloseTo(100 + 154, 6);
		expect(cam.y).toBeCloseTo(50, 6);
		expect(cam.isFitted).toBe(false);
	});

	it('honors minZoom and onlyIfOutside', () => {
		const cam = createLabCamera({ x: 0, y: 0, zoom: 0.5 });
		const insets: Partial<MapInsets> = { right: 308 };

		cam.centerOnWorld(0, 0, viewport, insets, { animate: false, onlyIfOutside: true });
		expect(cam.x).toBe(0);
		expect(cam.zoom).toBe(0.5);

		cam.centerOnWorld(2000, 0, viewport, insets, {
			animate: false,
			onlyIfOutside: true,
			minZoom: 1.05
		});
		expect(cam.zoom).toBeCloseTo(1.05, 6);
		expect(cam.x).toBeCloseTo(2000 + 154 / 1.05, 6);
	});
});
