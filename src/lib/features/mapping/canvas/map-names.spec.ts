// @module-tag mapping
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { WorkerGraphNode } from '../engine/graph.ts';
import type { TextSnapshot } from '../engine/text.ts';
import type { PlacedName } from '../labels/map-name-placement.ts';
import type { MapViewModel } from '../map-view-model.ts';
import { createMapNames, type MapNamesHost } from './map-names.svelte.ts';

// Fonts and the placement search need a browser; here they answer as the test says.
const fonts = vi.hoisted(() => ({ loaded: true, arrive: () => {} }));
const searches = vi.hoisted(() => ({ count: 0 }));
vi.mock('../labels/graph-text-metrics.ts', () => {
	const snapshot = (source: string) => ({ source, names: new Map(), headings: new Map() });
	return {
		textFontRequests: () => [],
		fontsLoadedFor: () => fonts.loaded,
		loadFonts: () =>
			new Promise<boolean>((resolve) => {
				fonts.arrive = () => resolve((fonts.loaded = true));
			}),
		measureTextSnapshot: () => snapshot('measured')
	};
});
vi.mock('../labels/map-name-placement.ts', async (original) => ({
	...(await original()),
	// Every name stands 10 to the right of its dot.
	placeAllNames: (scene: {
		drawn: ReadonlyMap<string, { x: number; y: number }>;
		camera: () => { zoom: number };
	}) => {
		searches.count += 1;
		return new Map(
			[...scene.drawn].map(([id, dot]) => [
				id,
				{
					x: dot.x + 10,
					y: dot.y,
					side: 'right',
					textAnchor: 'start',
					box: { left: dot.x + 10, right: dot.x + 50, top: dot.y - 7, bottom: dot.y + 7 }
				} as PlacedName
			])
		);
	}
}));

beforeEach(() => {
	fonts.loaded = true;
	searches.count = 0;
	vi.stubGlobal('requestAnimationFrame', () => 0);
	vi.stubGlobal('cancelAnimationFrame', () => undefined);
	vi.useFakeTimers({ toFake: ['requestAnimationFrame', 'cancelAnimationFrame'] });
	vi.stubGlobal('document', { fonts: {} });
});
afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});
const frame = () => vi.advanceTimersByTime(16);

const node = (id: string) => ({ id, name: id }) as unknown as WorkerGraphNode;

/** A Free map of Workers a and b, with a name at rest for a only. */
function setup() {
	const map = {
		zoom: 1,
		animating: false,
		hovered: '',
		key: 'one',
		surface: {} as HTMLElement | undefined
	};
	const nodes = [node('a'), node('b')];
	const dots = new Map([
		['a', { x: 0, y: 0 }],
		['b', { x: 100, y: 0 }]
	]);
	const viewModel = {
		isolated: false,
		selectedId: '',
		get hoveredId() {
			return map.hovered;
		},
		visibleNodes: nodes,
		ghostedIds: new Set(),
		spotlightIds: new Set(),
		highlightIds: undefined,
		restingLabelIds: new Set(['a']),
		get labelIds() {
			return new Set(map.hovered ? ['a', map.hovered] : ['a']);
		}
	} as unknown as MapViewModel;
	const host = {
		panZoom: () => ({ zoom: map.zoom, panX: 0, panY: 0, animating: map.animating }),
		surfaceElement: () => map.surface,
		size: () => ({ width: 800, height: 600 }),
		viewModel: () => viewModel,
		grouped: () => false,
		textStrings: () => ({ names: [{ id: 'a', text: 'a' }], headings: [], key: map.key }),
		measured: () => true,
		settled: () => ({ revision: 1, positions: dots }),
		hasPacket: () => false,
		regions: () => [],
		visibleIds: () => new Set(['a', 'b']),
		fitKey: () => 'fit',
		groupShift: () => new Map(),
		drawn: () => dots,
		landed: () => true,
		isolating: () => false,
		radiusFor: () => 5,
		baseRadiusFor: () => 5,
		fittingNames: () => false,
		nameAnchor: () => undefined
	} as unknown as MapNamesHost;
	return { map, names: createMapNames(host) };
}

const source = (text: TextSnapshot | undefined) => text?.source;

describe('measuring', () => {
	it('measures with loaded fonts, and estimates with no surface', () => {
		const { map, names } = setup();
		names.takeText();
		expect(source(names.text)).toBe('measured');
		map.surface = undefined;
		names.takeText();
		expect(source(names.text)).toBe('estimate');
	});

	it('stands on an estimate until a late font lands', async () => {
		fonts.loaded = false;
		const { names } = setup();
		names.takeText();
		expect(source(names.text)).toBe('estimate');
		fonts.arrive();
		await Promise.resolve();
		expect(source(names.text)).toBe('measured');
	});

	it('measures again only when the strings change', () => {
		const { map, names } = setup();
		names.takeText();
		const first = names.text;
		names.followText();
		expect(names.text).toBe(first);
		map.key = 'two';
		names.followText();
		expect(names.text).not.toBe(first);
	});
});

describe('freezing', () => {
	it('waits for the camera, then keeps the resting names and says so', () => {
		const { map, names } = setup();
		const ready = vi.fn();
		map.animating = true;
		names.freezeThen(ready);
		frame();
		expect(names.frozen).toBeUndefined();
		map.animating = false;
		frame();
		expect([...(names.frozen?.names.keys() ?? [])]).toEqual(['a']);
		expect(ready).toHaveBeenCalledOnce();
	});

	it('gives up after 180 frames, with the reason', () => {
		const { map, names } = setup();
		map.animating = true;
		names.freezeThen(() => {});
		for (let at = 0; at <= 180; at++) frame();
		expect(names.error).toContain('180 frames');
		expect(names.frozen).toBeUndefined();
	});

	it('moves frozen names with the camera without another search', () => {
		const { map, names } = setup();
		names.freezeThen(() => {});
		frame();
		const before = searches.count;
		map.zoom = 2;
		expect(names.restingBoxes(2, { x: 0, y: 0, width: 1, height: 1 })).toHaveLength(1);
		const placed = names.placements;
		expect([...placed.keys()]).toEqual(['a']);
		expect(searches.count).toBe(before);
	});

	it('attaches a hovered name that was not standing beside its dot', () => {
		const { map, names } = setup();
		names.freezeThen(() => {});
		frame();
		map.hovered = 'b';
		expect([...names.placements.keys()]).toEqual(['a', 'b']);
	});

	it('takes the freeze for stale when the strings change', () => {
		const { map, names } = setup();
		names.freezeThen(() => {});
		frame();
		map.key = 'two';
		expect(names.frozen).toBeUndefined();
		expect(names.lastNames?.has('a')).toBe(true);
		names.followScene();
		frame();
		expect(names.frozen).toBeDefined();
	});
});
