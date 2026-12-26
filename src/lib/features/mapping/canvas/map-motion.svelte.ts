/**
 * How the map moves from one drawing to the next: the first reveal of its ties and regions,
 * the glide that carries the dots to a new arrangement, the dots that leave with a filter, and
 * the fades that go in and out of Isolate with the camera. It says where every dot is drawn
 * and how solid each mark is; the canvas draws them.
 *
 * The canvas runs `followScene`, `followGlide`, `land` and `noteDrawing` in effects of its own. What
 * each reads through the host inside that call is what re-runs it. `land` restarts the glide, so a host
 * member stays a getter for one fact: reading more there would cut a glide short.
 */
import { untrack } from 'svelte';
import { cubicInOut, cubicOut } from 'svelte/easing';
import { SvelteMap } from 'svelte/reactivity';
import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
import type { WorkerGraphNode } from '../engine/graph.ts';
import type { Point } from '../layout/graph-layout.ts';
import type { PlacedName } from '../labels/map-name-placement.ts';
import { freezeName, type FrozenName } from '../map-frozen-names.ts';
import { linkOpacity, nodeOpacity, showsLabel } from '../map-style.ts';
import type { MapViewModel } from '../map-view-model.ts';
import { isolateGlideMs } from './map-camera.svelte.ts';
import type { PanZoom } from './map-pan-zoom.svelte.ts';

type MapLink = MapViewModel['visibleLinks'][number];
type Names = ReadonlyMap<string, FrozenName>;

/** What the motion reads from the canvas and tells it. */
export type MapMotionHost = {
	panZoom: () => Pick<PanZoom, 'animating' | 'glideProgress' | 'prepareGlide' | 'zoom'>;
	reducedMotion: () => boolean;
	/** The first reveal plays once for each. */
	worksiteId: () => string;
	/** One live object: its fields always answer for now, so keep the lists and not the object. */
	viewModel: () => MapViewModel;

	/** The arrangement the dots belong to. A drag keeps it, so a drag never glides. */
	revision: () => number;
	/** Where every dot rests, with what the organizer has moved. */
	positions: () => Map<string, Point>;

	/** A dot as drawn now, for the marks a filter takes away. */
	radiusFor: (node: WorkerGraphNode) => number;
	colorFor: (node: WorkerGraphNode) => string;
	/** Which regions hold one of these Workers. */
	regionKeys: (nodes: readonly WorkerGraphNode[], ids: ReadonlySet<string>) => Set<string>;
	/** The names standing now, which an Isolate move starts from. */
	names: () => Names | undefined;
	/** The names the next view will have, once an Isolate move knows where the camera goes. */
	nextNames: () => Names | undefined;

	/** The camera is still checking its first framing against the names. */
	fittingNames: () => boolean;
	/** An Isolate move starts or ends, so the camera's last target no longer counts. */
	onIsolateMove: () => void;
	/** The camera is framed and the dots rest: the drawing can be announced. */
	onReady: () => void;
};

const nobody: ReadonlySet<string> = new Set();
const noOpacities: ReadonlyMap<string, number> = new Map();

const setOf = (ids: Iterable<string>): ReadonlySet<string> => new Set(ids);
const idsOf = (items: readonly { id: string }[]): ReadonlySet<string> =>
	setOf(items.map((item) => item.id));
const byId = <T extends { id: string }, V>(
	items: readonly T[],
	value: (item: T) => V
): ReadonlyMap<string, V> => new Map(items.map((item) => [item.id, value(item)]));

export function createMapMotion(host: MapMotionHost) {
	/** Single 360 ms ease-out reveal of ties and region fills per Worksite mount (12.07). */
	let revealOpacity = $state(1);
	let revealFrame: number | undefined;
	let revealedWorksite = '';
	/** The organizer has touched the map: a reveal must not start under their hand. */
	let interacted = false;

	function finishReveal() {
		if (revealFrame !== undefined) {
			cancelAnimationFrame(revealFrame);
			revealFrame = undefined;
		}
		if (revealOpacity !== 1) revealOpacity = 1;
	}

	function startReveal() {
		const worksite = host.worksiteId() || '__default__';
		const seen = revealedWorksite === worksite;
		revealedWorksite = worksite;
		if (interacted || host.reducedMotion() || seen || host.viewModel().visibleNodes.length === 0) {
			revealOpacity = 1;
			return;
		}
		const start = performance.now();
		revealOpacity = 0.35;
		const step = (now: number) => {
			const progress = Math.min(1, (now - start) / MOTION_MS.reveal);
			revealOpacity = 0.35 + 0.65 * cubicOut(progress);
			revealFrame = progress < 1 ? requestAnimationFrame(step) : undefined;
		};
		revealFrame = requestAnimationFrame(step);
	}

	/** The drawn positions, published once per frame after the easing pass. */
	let drawn = $state.raw<Map<string, Point>>(new SvelteMap());
	/**
	 * Whether the drawn dots rest exactly on the arrangement's positions. Final
	 * paths are published for exactly those positions, so they draw only once the
	 * glide has arrived; in motion the direct ties between the dots draw.
	 */
	let landed = $state(false);
	/** Readiness waits for the settled drawing, not a placeholder of straight paths. */
	let readyPending = false;
	/**
	 * Whether the first drawing has been announced. Until then the dots land on whichever
	 * arrangement is current: the first framing can arrive with a second arrangement a tick
	 * behind it (once the names are measured), and gliding there would slide the whole map
	 * in just after it appears.
	 */
	let entered = false;
	let drawnRevision: number | undefined;
	let glideFrame: number | undefined;
	// Only paint the outgoing marks, never stale buttons or a second set of
	// layout inputs. The same landing that ends the move releases this snapshot.
	let departures = $state.raw<(Point & { id: string; radius: number; fill: string })[]>([]);

	function announce() {
		entered = true;
		host.onReady();
	}

	/** The camera has its final target: announce the drawing now, or once the dots land. */
	function framed() {
		if (landed) announce();
		else readyPending = true;
	}

	/** Lands the drawn dots exactly where they are drawn toward, with no further travel. */
	function landOn(target: Map<string, Point>) {
		drawn = new SvelteMap(target);
		departures = [];
		landed = true;
		if (readyPending && !host.fittingNames()) {
			readyPending = false;
			announce();
		}
	}

	/** Glides the dots to a new arrangement. Returns what stops a glide a newer one replaces. */
	function land(): (() => void) | undefined {
		const revision = host.revision();
		const sameScene = revision === drawnRevision && untrack(() => drawn.size > 0);
		drawnRevision = revision;
		if (host.reducedMotion() || sameScene || !entered) {
			// The static path, a manual move, Isolate toggles and the first drawing land on settled positions.
			landOn(host.positions());
			return undefined;
		}

		// Arrive at the same time on a fast display or after a missed frame.
		// A replacement scene starts from the last drawn frame, never from a stale target.
		const start = performance.now();
		const from = untrack(() => drawn);
		const target = host.positions();
		if (!from.size || !target.size) {
			landOn(target);
			return undefined;
		}
		landed = false;
		const step = (now: number) => {
			const fraction = Math.max(0, (now - start) / MOTION_MS.slow);
			if (fraction >= 1) {
				glideFrame = undefined;
				landOn(target);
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
			glideFrame = requestAnimationFrame(step);
		};
		glideFrame = requestAnimationFrame(step);

		return () => {
			if (glideFrame !== undefined) cancelAnimationFrame(glideFrame);
			glideFrame = undefined;
		};
	}

	/** What the map drew before the last change of view. */
	let before:
		{ nodes: readonly WorkerGraphNode[]; links: readonly MapLink[]; isolate: string } | undefined;
	/** An Isolate move is under way, in or out: the marks below fade with the camera's glide. */
	let isolating = $state(false);
	let glideStarted = false;
	let fadeTimer: ReturnType<typeof setTimeout> | undefined;
	/**
	 * The Workers and ties Isolate has just taken off the map. They stay mounted
	 * for the camera glide at their map coordinates and fade in lockstep with it.
	 */
	let leavingNodes = $state.raw<readonly WorkerGraphNode[]>([]);
	let leavingLinks = $state.raw<readonly MapLink[]>([]);
	let arrivingNodeIds = $state.raw(nobody);
	let arrivingLinkIds = $state.raw(nobody);
	/**
	 * How solid each mark and each drawn name is on the map now. The view model only ever answers
	 * for now, so what a change of view fades from has to be noted before it.
	 */
	let shownNodeOpacities = noOpacities;
	let shownLinkOpacities = noOpacities;
	let shownNameOpacities = noOpacities;
	/** Where the names stand part-way through a move, for one that starts before it ends. */
	let shownPlaces: Names | undefined;
	/** The same, as it was when the move began. */
	let nodeOpacities = noOpacities;
	let linkOpacities = noOpacities;
	let nameOpacities = noOpacities;
	let namesBefore = $state.raw<Names | undefined>(undefined);
	let regionsBefore = nobody;
	/**
	 * Everyone drawn before the change, in that order. The fading ones are drawn in their old places in
	 * the list: moving a mounted element to the end of its parent restarts its styles, and with them
	 * the fade, so a dot that moved would vanish at once instead.
	 */
	let nodesBefore = $state.raw<readonly WorkerGraphNode[]>([]);
	let linksBefore = $state.raw<readonly MapLink[]>([]);

	const leavingNodeIds = $derived(idsOf(leavingNodes));
	const leavingLinkIds = $derived(idsOf(leavingLinks));
	const nodes = $derived(
		leavingNodes.length
			? inOrder(nodesBefore, host.viewModel().visibleNodes)
			: host.viewModel().visibleNodes
	);
	const links = $derived(
		leavingLinks.length
			? inOrder(linksBefore, host.viewModel().visibleLinks)
			: host.viewModel().visibleLinks
	);

	function endIsolateMove() {
		clearTimeout(fadeTimer);
		fadeTimer = undefined;
		leavingNodes = [];
		leavingLinks = [];
		nodesBefore = [];
		linksBefore = [];
		arrivingNodeIds = nobody;
		arrivingLinkIds = nobody;
		nodeOpacities = noOpacities;
		linkOpacities = noOpacities;
		nameOpacities = noOpacities;
		regionsBefore = nobody;
		namesBefore = undefined;
		isolating = false;
		glideStarted = false;
		host.onIsolateMove();
	}

	function startIsolateMove(was: NonNullable<typeof before>) {
		const now = host.viewModel();
		const nowIds = idsOf(now.visibleNodes);
		const nowLinkIds = idsOf(now.visibleLinks);
		const wasIds = idsOf(was.nodes);
		const wasLinkIds = idsOf(was.links);
		nodesBefore = was.nodes;
		linksBefore = was.links;
		leavingNodes = was.nodes.filter((node) => !nowIds.has(node.id));
		leavingLinks = was.links.filter((link) => !nowLinkIds.has(link.id));
		arrivingNodeIds = idsOf(now.visibleNodes.filter((node) => !wasIds.has(node.id)));
		arrivingLinkIds = idsOf(now.visibleLinks.filter((link) => !wasLinkIds.has(link.id)));
		nodeOpacities = shownNodeOpacities;
		linkOpacities = shownLinkOpacities;
		nameOpacities = shownNameOpacities;
		regionsBefore = host.regionKeys(now.visibleNodes, wasIds);
		namesBefore = isolating ? shownPlaces : host.names();
		isolating = true;
		glideStarted = false;
		host.onIsolateMove();
		host.panZoom().prepareGlide();
		clearTimeout(fadeTimer);
		// A camera that never travels must not leave the map between two views.
		fadeTimer = setTimeout(endIsolateMove, isolateGlideMs + 250);
	}

	/**
	 * Notes what a change of view takes off the map. Run it before the drawing updates, so the
	 * dots Isolate removes are still in it when it does.
	 */
	function followScene() {
		const viewModel = host.viewModel();
		const nodes = viewModel.visibleNodes;
		const links = viewModel.visibleLinks;
		const isolate = viewModel.isolated ? viewModel.selectedId : '';
		untrack(() => {
			const was = before ?? { nodes: [], links: [], isolate: '' };
			before = { nodes, links, isolate };
			const still = host.reducedMotion();
			if (!still && !was.isolate && !isolate && nodes.length < was.nodes.length) {
				const kept = idsOf(nodes);
				departures = was.nodes.flatMap((node) => {
					const point = kept.has(node.id) ? undefined : drawn.get(node.id);
					if (!point) return [];
					const { id } = node;
					return [{ ...point, id, radius: host.radiusFor(node), fill: host.colorFor(node) }];
				});
			}
			if (departures.length && (isolate || nodes.length > was.nodes.length)) departures = [];
			if (!still && was.nodes.length > 0 && isolate !== was.isolate) startIsolateMove(was);
		});
	}

	/**
	 * Notes what is on the map, with the names drawn. Run it after each drawing: a hover or a
	 * selection changes how solid the marks are without changing who is on the map.
	 */
	function noteDrawing(placed: ReadonlyMap<string, PlacedName>) {
		const named = nodes.filter((node) => placed.has(node.id));
		shownNodeOpacities = byId(nodes, drawnNodeOpacity);
		shownLinkOpacities = byId(links, drawnLinkOpacity);
		shownNameOpacities = byId(named, drawnNameOpacity);
		const { zoom } = host.panZoom();
		shownPlaces = isolating
			? byId(named, (node) =>
					freezeName(placed.get(node.id)!, drawn.get(node.id)!, host.radiusFor(node), zoom)
				)
			: undefined;
	}

	/** Ends an Isolate move with the glide that carries it. */
	function followGlide() {
		const { animating, glideProgress } = host.panZoom();
		if (!isolating) return;
		if (animating) glideStarted = true;
		else if (glideStarted && glideProgress >= 1) untrack(endIsolateMove);
	}

	const pointed = (id: string) => {
		const { selectedId, hoveredId } = host.viewModel();
		return id === selectedId || id === hoveredId;
	};
	/** Whether the next view draws this name: it may want one that has no clear spot there. */
	const keepsName = (id: string) => {
		const viewModel = host.viewModel();
		if (leavingNodeIds.has(id) || !viewModel.labelIds.has(id) || !showsLabel(id, viewModel)) {
			return false;
		}
		return (host.nextNames()?.has(id) ?? true) || pointed(id);
	};
	/** Part-way through the move, by the camera. */
	const between = (from: number, to: number) => from + (to - from) * host.panZoom().glideProgress;

	function drawnNodeOpacity(node: WorkerGraphNode): number {
		if (leavingNodeIds.has(node.id)) {
			return isolating ? between(nodeOpacities.get(node.id) ?? 1, 0) : 0;
		}
		const rest = nodeOpacity(node, host.viewModel());
		return arrivingNodeIds.has(node.id) ? between(nodeOpacities.get(node.id) ?? 0, rest) : rest;
	}

	function drawnLinkOpacity(link: MapLink): number {
		if (leavingLinkIds.has(link.id)) {
			return isolating ? between(linkOpacities.get(link.id) ?? 0.5, 0) : 0;
		}
		const rest = linkOpacity(link, host.viewModel());
		return arrivingLinkIds.has(link.id) ? between(linkOpacities.get(link.id) ?? 0, rest) : rest;
	}

	/** A name can come or go on a dot that stays. */
	function drawnNameOpacity(node: WorkerGraphNode): number {
		const rest = nodeOpacity(node, host.viewModel());
		if (!isolating) return rest;
		return between(nameOpacities.get(node.id) ?? 0, keepsName(node.id) ? rest : 0);
	}

	return {
		get revealOpacity() {
			return revealOpacity;
		},
		get drawn() {
			return drawn;
		},
		get landed() {
			return landed;
		},
		get departures() {
			return departures;
		},
		get isolating() {
			return isolating;
		},
		/** Every Worker and tie to draw, with the ones Isolate is fading out in their old places. */
		get nodes() {
			return nodes;
		},
		get links() {
			return links;
		},
		/** Fading out with Isolate: drawn, but no longer a button. */
		isLeaving: (id: string) => leavingNodeIds.has(id),

		nodeOpacity: drawnNodeOpacity,
		linkOpacity: drawnLinkOpacity,
		nameOpacity: drawnNameOpacity,
		/** How far a region that was not on the map has faded in, on the way out of Isolate. */
		regionOpacity(key: string): number {
			const arriving = isolating && !host.viewModel().isolated && !regionsBefore.has(key);
			return arriving ? between(0, 1) : 1;
		},
		/**
		 * The place a name keeps during an Isolate move: the one it had if it was standing, or the
		 * one it will have. `beside` is a name with neither, next to its dot.
		 */
		nameDuringMove(id: string): FrozenName | 'beside' | undefined {
			const kept = nameOpacities.has(id) ? (namesBefore?.get(id) ?? 'beside') : undefined;
			if (!keepsName(id)) return kept;
			const place = kept === 'beside' ? undefined : kept;
			return place ?? host.nextNames()?.get(id) ?? (pointed(id) ? 'beside' : undefined);
		},

		followScene,
		noteDrawing,
		followGlide,
		land,
		framed,
		startReveal,
		finishReveal,
		/** The organizer's own hand on the map ends the reveal, and stops a later one starting. */
		interrupt() {
			interacted = true;
			finishReveal();
		},
		stop() {
			finishReveal();
			clearTimeout(fadeTimer);
		}
	};
}

/** What is drawn now with what is leaving, each in the place it had before. */
function inOrder<T extends { id: string }>(before: readonly T[], now: readonly T[]): T[] {
	const current = new Map(now.map((item) => [item.id, item]));
	const kept = idsOf(before);
	return [
		...before.map((item) => current.get(item.id) ?? item),
		...now.filter((item) => !kept.has(item.id))
	];
}
