// @module-tag mapping
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { Rect } from '../labels/map-name-framing.ts';
import { createMapCamera, isolateGlideMs, type MapCameraHost } from './map-camera.svelte.ts';
import { createPanZoom, fitCamera } from './map-pan-zoom.svelte.ts';

/** Animation frames on a clock the test moves. */
let now = 0;
let nextFrame = 1;
let frames = new Map<number, FrameRequestCallback>();
function step(ms = 16) {
	now += ms;
	const due = [...frames.values()];
	frames = new Map();
	for (const frame of due) frame(now);
}
/** Runs frames until none is waiting. */
function rest() {
	for (let count = 0; frames.size > 0; count += 1) {
		if (count > 400) throw new Error('The camera never came to rest.');
		step();
	}
}

beforeEach(() => {
	now = 0;
	frames = new Map();
	vi.stubGlobal('requestAnimationFrame', (frame: FrameRequestCallback) => {
		frames.set(nextFrame, frame);
		return nextFrame++;
	});
	vi.stubGlobal('cancelAnimationFrame', (id: number) => frames.delete(id));
	vi.spyOn(performance, 'now').mockImplementation(() => now);
});
afterEach(() => {
	vi.unstubAllGlobals();
	vi.restoreAllMocks();
});

const whole = [
	{ id: 'a', x: -400, y: -200, radius: 10 },
	{ id: 'b', x: 400, y: 200, radius: 10 },
	{ id: 'c', x: -100, y: -50, radius: 10 }
];

function setup(start: { grouped?: boolean; reduced?: boolean; isolated?: boolean } = {}) {
	const map = {
		width: 1000,
		height: 600,
		insets: { top: 0, right: 0, bottom: 0, left: 0 },
		layout: { key: 'l1', width: 1000, height: 600 },
		isolated: start.isolated ?? false,
		grouped: start.grouped ?? false,
		reduced: start.reduced ?? false,
		scene: 's1',
		revision: 0,
		selected: '',
		clipped: false as boolean | undefined,
		cap: undefined as number | undefined,
		/** The box of the layer as the browser painted it. */
		painted: { x: -100, y: -300, width: 500, height: 400 },
		boxes: undefined as ReturnType<MapCameraHost['dossierBoxes']>
	};
	const real = createPanZoom();
	const svg = { getBoundingClientRect: () => ({ width: map.width, height: map.height }) };
	real.layer = { ownerSVGElement: svg, getBBox: () => map.painted } as unknown as SVGGElement;
	/** The pan and zoom itself, with the browser's measurements answered from `map`. */
	const targetFor = (box: Rect, padding?: number, cap?: number, zoom?: number) =>
		fitCamera(
			box,
			{
				width: map.width,
				height: map.height,
				left: 0,
				top: 0,
				matrixE: map.width / 2,
				matrixF: map.height / 2,
				insets: map.insets
			},
			padding,
			cap,
			zoom
		);
	const panZoom = Object.create(real, {
		targetFor: { value: targetFor },
		fitTo: {
			value: (box: Rect, padding?: number, cap?: number) => {
				const target = targetFor(box, padding, cap);
				real.glideTo(target, { start: now - 1, duration: 1 });
				step(0);
				return target;
			}
		},
		centreOn: {
			value: (box: Rect, zoom = real.framedZoom) => real.setView(targetFor(box, 0, 4, zoom))
		},
		framedZoom: { get: () => real.framedZoom, set: (zoom: number) => (real.framedZoom = zoom) }
	}) as typeof real;
	const dots = () => (map.isolated ? whole.slice(1) : whole);
	const read: string[] = [];
	const events: string[] = [];
	const facts: MapCameraHost = {
		// Each value of the pan and zoom restarts whoever reads it, so it is recorded by name.
		panZoom: () =>
			new Proxy(panZoom, {
				get: (view, name) => {
					read.push(`panZoom.${String(name)}`);
					return Reflect.get(view, name, view);
				},
				set: (view, name, value) => Reflect.set(view, name, value, view)
			}),
		reducedMotion: () => map.reduced,
		size: () => ({ width: map.width, height: map.height }),
		freeCanvas: () => ({
			x: map.insets.left,
			y: map.insets.top,
			width: map.width - map.insets.left - map.insets.right,
			height: map.height - map.insets.top - map.insets.bottom
		}),
		layoutCanvas: () => map.layout,
		layoutKey: () => 'l1',
		measured: () => true,
		fitKey: () => `${map.scene}${map.isolated ? '#b' : ''}`,
		returnKey: () => map.scene,
		manualRevision: () => map.revision,
		isolated: () => map.isolated,
		grouped: () => map.grouped,
		composed: () => map.grouped,
		composedCap: () => map.cap,
		frame: () => ({ x: -410, y: -210, width: 820, height: 420 }),
		wholeFrame: () => ({ x: -410, y: -210, width: 820, height: 420 }),
		dots,
		landed: () => true,
		restingNameBoxes: () => [],
		namesClipped: () => map.clipped,
		onReframe: () => events.push('reframe'),
		onFramed: () => events.push('framed'),
		onFirstFrame: () => events.push('first'),
		selectedId: () => map.selected,
		sceneReady: () => true,
		isolateMoving: () => false,
		docked: () => true,
		dossierBoxes: () => map.boxes
	};
	const host = Object.fromEntries(
		Object.entries(facts).map(([name, fact]) => [
			name,
			(...args: never[]) => {
				read.push(name);
				return (fact as (...args: never[]) => unknown)(...args);
			}
		])
	) as unknown as MapCameraHost;
	const camera = createMapCamera(host);
	const shown = () => ({ zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY });
	/** What the canvas's effects do after a change. */
	const update = () => {
		camera.applyInsets();
		camera.followSize();
		const stop = camera.follow();
		rest();
		camera.followSize();
		return stop;
	};
	return { camera, map, panZoom, shown, update, read, events, targetFor };
}

describe('framing', () => {
	it('places the first framing at once, and announces it after the names were checked', () => {
		const { camera, events, panZoom, shown, targetFor, update } = setup();
		update();
		const fit = targetFor({ x: -410, y: -210, width: 820, height: 420 }, 28, 1.2);
		expect(shown()).toEqual(fit);
		expect(panZoom.framedZoom).toBe(fit.zoom);
		expect(camera.nameAnchor).toEqual(fit);
		expect(events).toEqual(['first', 'framed']);
	});

	it('lowers the camera 3% at a time while a name is clipped', () => {
		const { map, shown, targetFor, camera } = setup();
		const fit = targetFor({ x: -410, y: -210, width: 820, height: 420 }, 28, 1.2);
		map.clipped = true;
		camera.follow();
		step();
		step();
		step();
		map.clipped = false;
		rest();
		expect(shown().zoom).toBeCloseTo(fit.zoom * 0.97 ** 2, 10);
		expect(camera.fittingNames).toBe(false);
	});

	it('travels to a later scene, and a drag alone does not move the camera', () => {
		const { map, shown, update, camera, panZoom } = setup({ grouped: true });
		update();
		const before = shown();
		map.revision += 1;
		update();
		expect(shown()).toEqual(before);
		panZoom.panBy(90, 0);
		map.scene = 's2';
		camera.follow();
		step();
		step(160);
		expect(shown().panX).toBeGreaterThan(before.panX);
		expect(shown().panX).toBeLessThan(before.panX + 90);
		rest();
		expect(shown()).toEqual(before);
	});

	it('frames the drawn box of a later Free map with reduced motion', () => {
		const { camera, map, panZoom, shown, update, read, targetFor } = setup({ reduced: true });
		update();
		map.scene = 's2';
		read.length = 0;
		camera.follow();
		step();
		const fit = targetFor(map.painted, 28, 1.2);
		expect(shown()).toEqual(fit);
		expect(panZoom.animating).toBe(false);
		expect(panZoom.framedZoom).toBe(fit.zoom);
		expect(camera.wholeMapZoom).toBe(fit.zoom);
		expect(camera.nameAnchor).toEqual(fit);
		// The painted box already holds the names, so none are placed again.
		expect(read).not.toContain('restingNameBoxes');
	});

	it('follow reads only what should restart a framing', () => {
		const always = ['fitKey', 'measured', 'panZoom', 'panZoom.layer', 'layoutCanvas', 'layoutKey'];
		const whole = [...always, 'isolated', 'grouped', 'frame', 'reducedMotion'];
		const left = ['size', 'returnKey', 'panZoom.zoom', 'panZoom.panX', 'panZoom.panY'];
		const { camera, map, read, update } = setup();
		const reads = () => {
			read.length = 0;
			camera.follow();
			const found = [...new Set(read)].filter((name) => !name.startsWith('on')).sort();
			rest();
			return found;
		};
		expect(reads()).toEqual([...whole].sort());
		map.scene = 's2';
		expect(reads()).toEqual([...whole].sort());
		// Entering Isolate also reads the view to come back to.
		map.isolated = true;
		expect(reads()).toEqual([...always, 'isolated', ...left, 'panZoom.framedZoom'].sort());
		map.isolated = false;
		expect(reads()).toEqual([...whole].sort());
		map.grouped = true;
		map.scene = 's3';
		expect(reads()).toEqual([...whole, 'composedCap'].sort());
		update();
		expect(reads()).toEqual([...always].sort());
	});
});

describe('resize', () => {
	it('scales the camera and the 100%, and returns exactly at the old size', () => {
		const { camera, map, panZoom, shown, update } = setup();
		update();
		panZoom.panBy(60, 20);
		camera.followSize();
		const before = shown();
		const framed = panZoom.framedZoom;
		map.width = 500;
		map.height = 300;
		camera.followSize();
		expect(shown().zoom).toBeCloseTo(before.zoom / 2, 10);
		expect(shown().panX).toBeCloseTo(before.panX / 2, 10);
		expect(panZoom.framedZoom).toBeCloseTo(framed / 2, 10);
		expect(camera.wholeMapZoom).toBe(panZoom.framedZoom);
		map.width = 1000;
		map.height = 600;
		camera.followSize();
		expect(shown().zoom).toBeCloseTo(before.zoom, 10);
		expect(shown().panX).toBeCloseTo(before.panX, 10);
	});
});

describe('Isolate', () => {
	for (const reduced of [false, true]) {
		it(`frames the neighbourhood and returns to the exact camera${reduced ? ', at once with reduced motion' : ''}`, () => {
			const { camera, map, panZoom, shown, update, targetFor } = setup({ reduced });
			// Reduced motion frames the drawn box, which only a browser can measure, after the first.
			update();
			panZoom.zoomIn();
			panZoom.panBy(37, -11);
			camera.followSize();
			const before = shown();
			const framed = panZoom.framedZoom;
			map.isolated = true;
			camera.follow();
			step();
			if (!reduced) {
				step(isolateGlideMs / 2);
				expect(panZoom.animating).toBe(true);
			}
			rest();
			const near = targetFor({ x: -118, y: -68, width: 536, height: 286 }, 56, framed * 3);
			expect(shown().zoom).toBeCloseTo(near.zoom, 10);
			expect(panZoom.framedZoom).toBeCloseTo(near.zoom, 10);
			map.isolated = false;
			camera.follow();
			step();
			if (!reduced) {
				step(isolateGlideMs / 2);
				expect(shown().zoom).not.toBeCloseTo(before.zoom, 3);
			}
			rest();
			expect(shown()).toEqual(before);
			expect(panZoom.framedZoom).toBe(framed);
		});
	}

	it('returns to the same view scaled when the window changed meanwhile', () => {
		const { camera, map, panZoom, shown, update } = setup();
		update();
		panZoom.panBy(80, 0);
		camera.followSize();
		const before = shown();
		map.isolated = true;
		update();
		map.width = 500;
		map.height = 300;
		camera.followSize();
		map.isolated = false;
		update();
		expect(shown().zoom).toBeCloseTo(before.zoom / 2, 10);
		expect(shown().panX).toBeCloseTo(before.panX / 2, 10);
	});

	it('frames the whole map when the scene changed meanwhile', () => {
		const { map, panZoom, shown, update } = setup();
		update();
		const framed = shown();
		panZoom.panBy(80, 0);
		map.isolated = true;
		update();
		map.scene = 's2';
		map.isolated = false;
		update();
		expect(shown()).toEqual(framed);
	});
});

describe('the dossier', () => {
	const screen = (left: number, top: number, right: number, bottom: number) => ({
		left,
		top,
		right,
		bottom
	});
	function docked() {
		const kit = setup();
		kit.update();
		kit.map.boxes = {
			dot: screen(700, 300, 720, 320),
			name: screen(725, 303, 790, 317),
			canvas: screen(0, 0, 1000, 600),
			obstacles: [screen(668, 0, 988, 576)]
		};
		return kit;
	}

	it('nudges a newly selected Worker clear of the card, once', () => {
		const { camera, map, shown } = docked();
		const before = shown();
		map.selected = 'b';
		camera.followSelection();
		rest();
		// The name's right edge ends 12 px left of the card.
		expect(shown()).toEqual({ ...before, panX: before.panX - (790 - (668 - 12)) });
		camera.followSelection();
		expect(frames.size).toBe(0);
	});

	it('leaves the camera where Isolate returned it', () => {
		const { camera, map, shown, update } = docked();
		const before = shown();
		map.isolated = true;
		map.selected = 'b';
		update();
		map.isolated = false;
		update();
		camera.followSelection();
		rest();
		expect(shown()).toEqual(before);
	});
});

describe('Reset', () => {
	it('returns a Free map to its first framing, and refits once a card covers part of it', () => {
		const { camera, map, panZoom, shown, update } = setup();
		update();
		const framed = shown();
		panZoom.zoomIn();
		panZoom.panBy(200, 90);
		camera.reset();
		expect(shown()).toEqual(framed);
		map.insets.right = 332;
		camera.reset();
		expect(shown().panX).toBeLessThan(framed.panX);
	});

	it('returns a composed drawing to its own fit', () => {
		const { camera, map, panZoom, shown, update, targetFor } = setup({ grouped: true });
		map.cap = 0.9;
		update();
		panZoom.zoomIn();
		panZoom.panBy(200, 90);
		// A card over the canvas, so the drawing's own fit differs from the framing it had.
		map.insets.right = 332;
		camera.reset();
		const fit = targetFor({ x: -410, y: -210, width: 820, height: 420 }, 28, 0.9);
		expect(shown()).toEqual(fit);
		expect(panZoom.framedZoom).toBe(fit.zoom);
		expect(camera.wholeMapZoom).toBe(fit.zoom);
	});

	it('stays in Isolate, at its own 100%', () => {
		const { camera, map, panZoom, shown, update } = setup();
		update();
		map.isolated = true;
		update();
		const near = shown();
		panZoom.panBy(200, 90);
		camera.reset();
		expect(shown().zoom).toBeCloseTo(near.zoom, 10);
		expect(shown().panX).toBeCloseTo(near.panX, 10);
	});
});
