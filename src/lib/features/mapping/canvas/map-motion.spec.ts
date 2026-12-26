// @module-tag mapping
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { WorkerGraphNode } from '../engine/graph.ts';
import { attachName, thawName, type FrozenName } from '../map-frozen-names.ts';
import type { MapViewModel } from '../map-view-model.ts';
import { isolateGlideMs } from './map-camera.svelte.ts';
import { createMapMotion, type MapMotionHost } from './map-motion.svelte.ts';
import { createPanZoom } from './map-pan-zoom.svelte.ts';

// Animation frames, timers and the clock all follow the test, so nothing waits.
beforeEach(() => {
	vi.stubGlobal('requestAnimationFrame', () => 0);
	vi.stubGlobal('cancelAnimationFrame', () => undefined);
	vi.useFakeTimers({
		toFake: [
			'requestAnimationFrame',
			'cancelAnimationFrame',
			'setTimeout',
			'clearTimeout',
			'performance'
		]
	});
});
afterEach(() => {
	vi.useRealTimers();
	vi.unstubAllGlobals();
});
const run = (ms: number) => vi.advanceTimersByTime(ms);

const node = (id: string) => ({ id, name: id }) as unknown as WorkerGraphNode;
const link = (source: string, target: string) =>
	({
		id: `${source}-${target}`,
		source,
		target
	}) as unknown as MapViewModel['visibleLinks'][number];
const name = (side: FrozenName['side']) => ({ side }) as FrozenName;

/** A map of named Workers a, b, c and d in a row, tied one to the next. */
function setup(start: { reduced?: boolean; enter?: boolean } = {}) {
	const panZoom = createPanZoom();
	const map = {
		reduced: start.reduced ?? false,
		worksite: 'w1',
		ids: ['a', 'b', 'c', 'd'],
		isolated: '',
		selected: '',
		/** Who Isolate keeps, and who has a name in each view. */
		kept: 'bc',
		named: { whole: 'ab', isolate: 'bc' },
		spotlight: new Set<string>(),
		/** Where the dots rest: `x` for a, and 100 more for each after it. */
		x: 0,
		revision: 1,
		fitting: false,
		names: new Map([
			['a', name('left')],
			['b', name('right')]
		]),
		next: undefined as Map<string, FrozenName> | undefined
	};
	const visible = () => (map.isolated ? map.ids.filter((id) => map.kept.includes(id)) : map.ids);
	const named = () => new Set(map.isolated ? map.named.isolate : map.named.whole);
	// One object of getters, as the page hands the canvas: what is kept of it changes with the map.
	const viewModel = {
		get isolated() {
			return map.isolated !== '';
		},
		get selectedId() {
			return map.selected || map.isolated;
		},
		hoveredId: '',
		get visibleNodes() {
			return visible().map(node);
		},
		get visibleLinks() {
			const ids = visible();
			return ids.slice(1).map((id, at) => link(ids[at]!, id));
		},
		// As it starts, Isolate names c as well, and takes a off the map.
		get labelIds() {
			return named();
		},
		ghostedIds: new Set(),
		get spotlightIds() {
			return map.spotlight;
		},
		highlightIds: undefined,
		linkRegions: new Map()
	} as unknown as MapViewModel;
	const read: string[] = [];
	const events: string[] = [];
	const facts: MapMotionHost = {
		panZoom: () => panZoom,
		reducedMotion: () => map.reduced,
		worksiteId: () => map.worksite,
		viewModel: () => viewModel,
		revision: () => map.revision,
		positions: () => new Map(map.ids.map((id, at) => [id, { x: map.x + at * 100, y: 0 }])),
		radiusFor: () => 5,
		colorFor: () => 'red',
		regionKeys: (nodes, ids) =>
			new Set(nodes.filter((one) => ids.has(one.id)).map((one) => `group ${one.id}`)),
		names: () => map.names,
		nextNames: () => map.next,
		fittingNames: () => map.fitting,
		onIsolateMove: () => events.push('isolate'),
		onReady: () => events.push('ready')
	};
	const host = Object.fromEntries(
		Object.entries(facts).map(([fact, value]) => [
			fact,
			(...args: never[]) => {
				read.push(fact);
				return (value as (...args: never[]) => unknown)(...args);
			}
		])
	) as unknown as MapMotionHost;
	const motion = createMapMotion(host);
	let stop: (() => void) | undefined;
	/** What the canvas's effects do after a change of data or layout. */
	const update = () => {
		motion.followScene();
		motion.followGlide();
		stop?.();
		stop = motion.land();
		draw();
	};
	/** These names are drawn, right of their dots. */
	const note = (ids: Iterable<string>) =>
		motion.noteDrawing(
			new Map(
				[...ids].map((id) => [
					id,
					attachName(motion.drawn.get(id)!, 5, { width: 40, height: 14 }, panZoom.zoom)
				])
			)
		);
	/** The canvas notes each drawing: every name that is wanted, or on its way in or out. */
	const draw = () =>
		note(
			motion.nodes
				.map(({ id }) => id)
				.filter((id) => (motion.isolating ? motion.nameDuringMove(id) : named().has(id)))
		);
	/** One frame at a time, with the effect that watches the camera. */
	const play = (ms: number) => {
		for (let at = 0; at < ms; at += 16) {
			run(16);
			motion.followGlide();
			draw();
		}
	};
	const isolate = (id: string) => {
		map.isolated = id;
		map.selected = 'b';
		update();
		panZoom.glideTo(
			{ zoom: id ? 2 : 1, panX: 0, panY: 0 },
			{ start: performance.now(), duration: isolateGlideMs }
		);
		motion.followGlide();
	};
	const relayout = (x: number) => {
		map.x = x;
		map.revision += 1;
		update();
	};
	const x = (id = 'a') => motion.drawn.get(id)?.x;
	update();
	if (start.enter !== false) motion.framed();
	return { draw, events, isolate, map, motion, note, panZoom, play, read, relayout, update, x };
}

describe('the first reveal', () => {
	it('brings ties and regions up from 35% in 360 ms, once for each Worksite', () => {
		const { map, motion } = setup();
		motion.startReveal();
		expect(motion.revealOpacity).toBe(0.35);
		run(176);
		expect(motion.revealOpacity).toBeCloseTo(0.35 + 0.65 * (1 - (1 - 176 / 360) ** 3), 2);
		run(200);
		expect(motion.revealOpacity).toBe(1);
		motion.startReveal();
		expect(motion.revealOpacity).toBe(1);
		map.worksite = 'w2';
		motion.startReveal();
		expect(motion.revealOpacity).toBe(0.35);
	});

	it('ends at once under the organizer’s hand, and never starts after it', () => {
		const { map, motion } = setup();
		motion.startReveal();
		run(100);
		motion.interrupt();
		expect(motion.revealOpacity).toBe(1);
		run(100);
		expect(motion.revealOpacity).toBe(1);
		map.worksite = 'w2';
		motion.startReveal();
		expect(motion.revealOpacity).toBe(1);
	});

	it('ends when a new framing begins, and does not play with reduced motion', () => {
		const { motion } = setup();
		motion.startReveal();
		run(100);
		motion.finishReveal();
		run(100);
		expect(motion.revealOpacity).toBe(1);
		const still = setup({ reduced: true });
		still.motion.startReveal();
		expect(still.motion.revealOpacity).toBe(1);
	});
});

describe('landing', () => {
	it('puts the first drawing in place, and announces it once the camera is framed', () => {
		const { events, motion, relayout, x } = setup({ enter: false });
		expect(motion.landed).toBe(true);
		// A second arrangement a tick behind the first must not slide in.
		relayout(80);
		expect(x()).toBe(80);
		expect(events).toEqual([]);
		motion.framed();
		expect(events).toEqual(['ready']);
	});

	it('glides to a new arrangement in 320 ms and lands on it exactly', () => {
		const { events, motion, play, relayout, x } = setup();
		relayout(100);
		expect(motion.landed).toBe(false);
		expect(x()).toBe(0);
		motion.framed();
		play(160);
		expect(x()).toBeCloseTo(50, 5);
		play(144);
		expect(motion.landed).toBe(false);
		expect(x()).toBeGreaterThan(98);
		expect(events).toEqual(['ready']);
		play(16);
		expect(x()).toBe(100);
		expect(motion.landed).toBe(true);
		expect(events).toEqual(['ready', 'ready']);
	});

	it('starts a second glide from where the dots are, and drops the first', () => {
		const { play, relayout, x } = setup();
		relayout(100);
		play(160);
		const at = x()!;
		relayout(-300);
		expect(x()).toBe(at);
		play(16);
		expect(Math.abs(x()! - at)).toBeLessThan(3);
		play(320);
		expect(x()).toBe(-300);
	});

	it('follows a drag without a glide, also during one', () => {
		const { map, motion, play, relayout, update, x } = setup();
		map.x = 30;
		update();
		expect(x()).toBe(30);
		relayout(100);
		play(160);
		map.x = 110;
		update();
		expect(x()).toBe(110);
		expect(motion.landed).toBe(true);
		play(320);
		expect(x()).toBe(110);
	});

	it('lands at once with reduced motion', () => {
		const { motion, relayout, x } = setup({ reduced: true });
		relayout(100);
		expect(x()).toBe(100);
		expect(motion.landed).toBe(true);
	});

	it('waits for the names to be fitted before it announces', () => {
		const { events, map, motion, play, relayout, update } = setup();
		relayout(100);
		motion.framed();
		map.fitting = true;
		play(336);
		expect(events).toEqual(['ready']);
		map.fitting = false;
		update();
		expect(events).toEqual(['ready', 'ready']);
	});

	it('land reads only what should restart a glide', () => {
		const { map, motion, read } = setup();
		const reads = () => {
			read.length = 0;
			motion.land();
			return [...new Set(read)].sort();
		};
		expect(reads()).toEqual(['positions', 'reducedMotion', 'revision']);
		map.revision += 1;
		expect(reads()).toEqual(['positions', 'reducedMotion', 'revision']);
	});

	it('fades out the dots a filter removes where they stood, until the rest have landed', () => {
		const { map, motion, play, relayout } = setup();
		map.ids = ['a', 'b'];
		relayout(100);
		expect(motion.departures).toEqual([
			{ id: 'c', x: 200, y: 0, radius: 5, fill: 'red' },
			{ id: 'd', x: 300, y: 0, radius: 5, fill: 'red' }
		]);
		play(336);
		expect(motion.departures).toEqual([]);
		map.ids = ['a', 'b', 'c'];
		relayout(100);
		play(336);
		map.reduced = true;
		map.ids = ['a'];
		motion.followScene();
		expect(motion.departures).toEqual([]);
	});
});

describe('Isolate', () => {
	const ids = (items: readonly { id: string }[]) => items.map(({ id }) => id);

	it('keeps what leaves in its old place, and fades it with the camera', () => {
		const { events, isolate, motion, panZoom, play } = setup();
		isolate('b');
		expect(motion.isolating).toBe(true);
		expect(events).toEqual(['ready', 'isolate']);
		expect(ids(motion.nodes)).toEqual(['a', 'b', 'c', 'd']);
		expect(ids(motion.links)).toEqual(['a-b', 'b-c', 'c-d']);
		expect(motion.isLeaving('a')).toBe(true);
		expect(motion.nodeOpacity(node('a'))).toBe(1);
		const tie = motion.linkOpacity(link('a', 'b'));
		play(208);
		const left = 1 - panZoom.glideProgress;
		expect(left).toBeGreaterThan(0.4);
		expect(left).toBeLessThan(0.6);
		expect(motion.nodeOpacity(node('a'))).toBeCloseTo(left, 10);
		expect(motion.nodeOpacity(node('b'))).toBe(1);
		expect(motion.linkOpacity(link('a', 'b'))).toBeCloseTo(tie * left, 10);
		play(240);
		expect(motion.isolating).toBe(false);
		expect(events).toEqual(['ready', 'isolate', 'isolate']);
		expect(ids(motion.nodes)).toEqual(['b', 'c']);
	});

	it('is armed before the camera starts, so nothing that arrives flashes', () => {
		const { draw, map, motion, update } = setup();
		map.isolated = 'b';
		update();
		expect(motion.nodeOpacity(node('a'))).toBe(1);
		run(700);
		draw();
		map.isolated = '';
		update();
		expect(motion.nodeOpacity(node('a'))).toBe(0);
	});

	it('brings back what arrives with the camera', () => {
		const { isolate, motion, panZoom, play } = setup();
		isolate('b');
		play(448);
		isolate('');
		expect(motion.nodeOpacity(node('a'))).toBe(0);
		expect(motion.linkOpacity(link('a', 'b'))).toBe(0);
		expect(motion.regionOpacity('group a')).toBe(0);
		expect(motion.regionOpacity('group b')).toBe(1);
		play(208);
		const seen = panZoom.glideProgress;
		expect(motion.nodeOpacity(node('a'))).toBeCloseTo(seen, 10);
		expect(motion.nameOpacity(node('a'))).toBeCloseTo(seen, 10);
		expect(motion.regionOpacity('group a')).toBeCloseTo(seen, 10);
		play(240);
		expect(motion.nodeOpacity(node('a'))).toBe(1);
		expect(motion.regionOpacity('group a')).toBe(1);
	});

	it('fades a leaving name from where it stood and an arriving one in, on dots that stay', () => {
		const { isolate, map, motion, note, panZoom, play } = setup();
		// All three stay on the map: b keeps its name, c loses it and d gains one.
		map.kept = 'bcd';
		map.named = { whole: 'bc', isolate: 'bd' };
		map.names = new Map([
			['b', name('right')],
			['c', name('above')]
		]);
		map.next = new Map([
			['b', name('left')],
			['d', name('below')]
		]);
		motion.followScene();
		note('bc');
		isolate('b');
		expect(motion.nameDuringMove('c')).toEqual(name('above'));
		expect(motion.nameOpacity(node('b'))).toBe(1);
		expect(motion.nameOpacity(node('c'))).toBe(1);
		expect(motion.nameOpacity(node('d'))).toBe(0);
		play(208);
		const seen = panZoom.glideProgress;
		expect(motion.nameOpacity(node('b'))).toBe(1);
		expect(motion.nameOpacity(node('c'))).toBeCloseTo(1 - seen, 10);
		expect(motion.nameOpacity(node('d'))).toBeCloseTo(seen, 10);
		expect(motion.nodeOpacity(node('c'))).toBe(1);
	});

	it('starts a fade from how solid the mark was as last drawn', () => {
		const { draw, isolate, map, motion } = setup();
		// A selection fades everyone else, without changing who is on the map.
		map.spotlight = new Set('bc');
		draw();
		map.spotlight = new Set();
		isolate('b');
		expect(motion.nodeOpacity(node('a'))).toBe(0.28);
		expect(motion.nameOpacity(node('a'))).toBe(0.28);
		expect(motion.linkOpacity(link('a', 'b'))).toBe(0.12);
	});

	it('does not bring in a name to fade it out if it was not drawn', () => {
		const { isolate, map, motion, note } = setup();
		map.kept = 'bcd';
		map.named = { whole: 'bc', isolate: 'b' };
		motion.followScene();
		// No spot was clear for c’s name.
		note('b');
		map.next = new Map();
		isolate('b');
		expect(motion.nameDuringMove('c')).toBeUndefined();
	});

	it('keeps a standing name where it was, and gives a new one its final place', () => {
		const { isolate, map, motion, play } = setup();
		const next = new Map([
			['b', name('above')],
			['c', name('below')]
		]);
		isolate('b');
		// The canvas freezes the new scene's names while the camera still travels.
		map.names = map.next = next;
		play(208);
		expect(motion.nameDuringMove('b')).toEqual(name('right'));
		expect(motion.nameDuringMove('c')).toEqual(name('below'));
		expect(motion.nameDuringMove('d')).toBeUndefined();
		expect(motion.nameOpacity(node('b'))).toBe(1);
	});

	it('ends when the organizer stops the camera, and when the camera never moves', () => {
		const { isolate, map, motion, panZoom, play, update } = setup();
		isolate('b');
		play(100);
		panZoom.panBy(5, 0);
		motion.followGlide();
		expect(motion.isolating).toBe(false);
		map.isolated = '';
		update();
		expect(motion.isolating).toBe(true);
		run(isolateGlideMs + 249);
		expect(motion.isolating).toBe(true);
		run(1);
		expect(motion.isolating).toBe(false);
	});

	it('turns round part-way without cutting the second fade short', () => {
		const { isolate, motion, play } = setup();
		isolate('b');
		play(400);
		isolate('');
		// Past the first fade's own limit, 670 ms after it began.
		play(304);
		expect(motion.isolating).toBe(true);
		play(144);
		expect(motion.isolating).toBe(false);
		expect(ids(motion.nodes)).toEqual(['a', 'b', 'c', 'd']);
	});

	it('turns round part-way with every mark as solid, and every name where it was', () => {
		const { isolate, map, motion, play } = setup();
		const next = new Map([
			['b', name('above')],
			['c', name('below')]
		]);
		map.next = next;
		isolate('b');
		play(208);
		// a's name is on its way out, and c's on its way in.
		const solid = () => [
			...['a', 'b', 'c'].map((id) => motion.nameOpacity(node(id))),
			...['a', 'b', 'd'].map((id) => motion.nodeOpacity(node(id))),
			motion.linkOpacity(link('a', 'b'))
		];
		const before = solid();
		expect(before[0]).toBeGreaterThan(0.4);
		expect(before[2]).toBeGreaterThan(0.4);

		map.next = undefined;
		isolate('');
		solid().forEach((now, at) => expect(now).toBeCloseTo(before[at]!, 10));
		const at = motion.nameDuringMove('c');
		expect(at).not.toBe('beside');
		const dot = motion.drawn.get('c')!;
		expect(thawName(at as FrozenName, dot, 5, 1.5).x).toBeGreaterThan(dot.x);
		play(448);
		expect(solid().slice(0, 6)).toEqual([1, 1, 1, 1, 1, 1]);
	});

	it('fades out a name that the next view has no clear spot for', () => {
		const { isolate, map, motion, panZoom, play } = setup();
		// b's name is wanted in both.
		map.next = new Map([['c', name('below')]]);
		isolate('b');
		// The Worker picked is always named, so pick another.
		map.selected = 'c';
		expect(motion.nameDuringMove('b')).toEqual(name('right'));
		expect(motion.nameOpacity(node('b'))).toBe(1);
		play(208);
		expect(motion.nameOpacity(node('b'))).toBeCloseTo(1 - panZoom.glideProgress, 10);
	});

	it('changes at once with reduced motion', () => {
		const { map, motion, update } = setup({ reduced: true });
		map.isolated = 'b';
		update();
		expect(motion.isolating).toBe(false);
		expect(ids(motion.nodes)).toEqual(['b', 'c']);
		expect(motion.nodeOpacity(node('b'))).toBe(1);
		expect(motion.nameOpacity(node('c'))).toBe(1);
	});
});
