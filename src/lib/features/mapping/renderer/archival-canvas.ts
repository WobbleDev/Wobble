import {
	dotScale,
	freeOverview,
	ordinaryWidth,
	screenRadius,
	tieWidth,
	trunkWidth
} from '../solver/route-audit.ts';
import type {
	Assessment,
	CameraState,
	LayoutScene,
	PositionedNode,
	RoutedEdge,
	Vec2
} from '../solver/types.ts';
import { FocusIndex, type FocusRegion } from './focus-layer.ts';
import {
	ScenePaths,
	edgeKey,
	prepareTerminal,
	strokeTerminal,
	terminalExit,
	type Terminal
} from './geometry.ts';
import { LabelRoutes } from './label-routes.ts';
import { getAssessmentColor, getCanvasTokens } from './palette.ts';
import type {
	MapInsets,
	MapRenderState,
	RenderedHullHeading,
	RenderedLabels,
	RenderedWorkerLabel,
	ThemeMode,
	ViewportSize
} from './types.ts';
import { WorkerBatches, circles } from './worker-batches.ts';

function clamp(v: number, lo: number, hi: number): number {
	return Math.max(lo, Math.min(hi, v));
}

function easeOutCubic(t: number): number {
	const f = 1 - clamp(t, 0, 1);
	return 1 - f * f * f;
}

function hashUnit(str: string): number {
	let h = 2166136261;
	for (let i = 0; i < str.length; i += 1) {
		h ^= str.charCodeAt(i);
		h = Math.imul(h, 16777619);
	}
	return ((h >>> 0) % 1000) / 1000;
}

const CACHE_PIXELS = 16_000_000;
const GHOSTED_NODE_OPACITY = 0.35;
const GHOSTED_TIE_OPACITY = 0.16;
const GHOSTED_LABEL_OPACITY = 0.56;

function insetKeyOf(insets?: Partial<MapInsets>): string {
	if (!insets) return '0,0,0,0';
	return `${Math.max(0, insets.left ?? 0)},${Math.max(0, insets.right ?? 0)},${Math.max(0, insets.top ?? 0)},${Math.max(0, insets.bottom ?? 0)}`;
}

interface SnapshotKey {
	theme: ThemeMode;
	hidden: ReadonlySet<string>;
	hiddenEdges: ReadonlySet<string> | undefined;
	colorForAssessment: ((assessment: Assessment) => string) | undefined;
	primaryLabels: ReadonlyMap<string, string> | undefined;
	secondaryLabels: ReadonlyMap<string, string> | undefined;
	unconnectedLabel: string | undefined;
	insetKey: string;
}

function sameSnapshotKey(a: SnapshotKey, state: MapRenderState): boolean {
	return (
		a.theme === state.theme &&
		a.hidden === state.hiddenNodeIds &&
		a.hiddenEdges === state.hiddenEdgeSet &&
		a.colorForAssessment === state.colorForAssessment &&
		a.primaryLabels === state.primaryLabels &&
		a.secondaryLabels === state.secondaryLabels &&
		a.unconnectedLabel === state.unconnectedLabel &&
		a.insetKey === insetKeyOf(state.insets)
	);
}

function snapshotKey(state: MapRenderState): SnapshotKey {
	return {
		theme: state.theme,
		hidden: state.hiddenNodeIds,
		hiddenEdges: state.hiddenEdgeSet,
		colorForAssessment: state.colorForAssessment,
		primaryLabels: state.primaryLabels,
		secondaryLabels: state.secondaryLabels,
		unconnectedLabel: state.unconnectedLabel,
		insetKey: insetKeyOf(state.insets)
	};
}

export class ArchivalMapRenderer {
	private readonly curves = new Map<RoutedEdge, [Terminal | null, Terminal | null]>();
	private readonly paths = new ScenePaths();
	private badges = new Map<string, [number, number, number, number]>();
	private renderedWorkers: RenderedWorkerLabel[] = [];
	private renderedHulls: RenderedHullHeading[] = [];
	private labelRoutes: LabelRoutes | null = null;
	private connectorScores = new Map<string, number>();
	private departmentRanks = new Map<string, number>();

	hitBadge([x, y]: Vec2): string | null {
		for (const [id, [left, top, right, bottom]] of this.badges) {
			if (x >= left && x <= right && y >= top && y <= bottom) return id;
		}
		return null;
	}

	getRenderedLabels(): RenderedLabels {
		return {
			workers: this.renderedWorkers,
			hulls: this.renderedHulls
		};
	}

	private scene: LayoutScene | null = null;
	private nodeById = new Map<string, PositionedNode>();
	private adj = new Map<string, Set<string>>();

	private positions = new Map<string, Vec2>();
	private prevPositions = new Map<string, Vec2>();
	private morphStartMs = 0;
	private morphDurationMs = 520;
	private morphActive = false;

	private grainPatternLight: CanvasPattern | null = null;
	private grainPatternDark: CanvasPattern | null = null;

	setScene(nextScene: LayoutScene | null, animate = true): void {
		this.motion.length = 0;
		this.focusIndex = null;
		this.focusLayer = null;
		this.ordinary = null;
		const prev = this.scene;
		const sameDataset = prev !== null && nextScene !== null && prev.dataset === nextScene.dataset;

		if (animate && sameDataset && prev) {
			const now = performance.now();
			const from = new Map<string, Vec2>();
			for (const n of prev.nodes) from.set(n.id, this.getNodePosition(n, now));
			this.prevPositions = from;
			this.morphStartMs = now;
			this.morphActive = true;
		} else {
			this.prevPositions.clear();
			this.morphActive = false;
		}

		this.badges.clear();
		this.renderedWorkers = [];
		this.renderedHulls = [];
		this.departmentRanks.clear();
		this.connectorScores.clear();
		this.labelRoutes = null;
		this.scene = nextScene;
		this.positions.clear();
		this.curves.clear();
		this.nodeById.clear();
		this.adj.clear();
		if (!nextScene) return;

		for (const node of nextScene.nodes) {
			this.positions.set(node.id, [node.x, node.y]);
			this.nodeById.set(node.id, node);
			this.adj.set(node.id, new Set<string>());
		}
		for (const hull of nextScene.hulls) {
			if (hull.depth !== 0) continue;
			// Stable ranking keeps the same people in place as the camera zooms.
			const members = hull.member_ids.map((id) => this.nodeById.get(id)!);
			members.sort((a, b) => b.degree - a.degree || b.weighted_degree - a.weighted_degree);
			members.forEach((node, rank) => this.departmentRanks.set(node.id, rank));
		}
		for (const edge of nextScene.edges) {
			if (nextScene.nodes.length > 600 && !edge.is_spline && edge.points.length === 3) {
				this.curves.set(edge, [
					prepareTerminal(edge.points, false),
					prepareTerminal(edge.points, true)
				]);
			}
			this.adj.get(edge.source)?.add(edge.target);
			this.adj.get(edge.target)?.add(edge.source);
		}
		if (!nextScene.config.grouping_keys.length && nextScene.nodes.length > 140) {
			// Keep a few alternatives per network so a crowded connector can
			// yield to one with room for an adjacent name.
			const byNetwork = new Map<number, PositionedNode[]>();
			for (const node of nextScene.nodes) {
				if (node.degree < 2) continue;
				const outside = new Set<number>();
				for (const id of this.adj.get(node.id)!) {
					const other = this.nodeById.get(id)!;
					if (other.community_id !== node.community_id) outside.add(other.community_id);
				}
				if (!outside.size) continue;
				const key = node.region_id ?? node.community_id;
				const list = byNetwork.get(key) ?? [];
				list.push(node);
				byNetwork.set(key, list);
				this.connectorScores.set(node.id, outside.size * 100 + Math.min(20, node.degree));
			}
			for (const list of byNetwork.values()) {
				list.sort((a, b) => this.connectorScores.get(b.id)! - this.connectorScores.get(a.id)!);
				for (const node of list.slice(6)) this.connectorScores.delete(node.id);
			}
		}
	}

	isAnimating(nowMs: number): boolean {
		if (!this.morphActive) return false;
		if (nowMs - this.morphStartMs >= this.morphDurationMs) {
			this.morphActive = false;
			return false;
		}
		return true;
	}

	getMorphProgress(nowMs: number): number {
		if (!this.morphActive) return 1;
		const raw = (nowMs - this.morphStartMs) / this.morphDurationMs;
		if (raw >= 1) {
			this.morphActive = false;
			return 1;
		}
		return easeOutCubic(raw);
	}

	getNodePosition(node: PositionedNode, nowMs: number): Vec2 {
		if (!this.morphActive) return [node.x, node.y];
		const from = this.prevPositions.get(node.id);
		if (!from) return [node.x, node.y];
		const t = this.getMorphProgress(nowMs);
		const dx = node.x - from[0];
		const dy = node.y - from[1];
		const dist = Math.hypot(dx, dy);
		const arcLift = Math.sin(Math.PI * t) * Math.min(18, dist * 0.08);
		const sign = hashUnit(node.id) > 0.5 ? 1 : -1;
		const nx = dist > 1 ? -dy / dist : 0;
		const ny = dist > 1 ? dx / dist : 0;
		return [from[0] + dx * t + nx * arcLift * sign, from[1] + dy * t + ny * arcLift * sign];
	}

	resize(canvas: HTMLCanvasElement): ViewportSize {
		const rect = canvas.getBoundingClientRect();
		const dpr = window.devicePixelRatio || 1;
		const cssWidth = Math.max(1, rect.width);
		const cssHeight = Math.max(1, rect.height);
		const backingW = Math.max(1, Math.round(cssWidth * dpr));
		const backingH = Math.max(1, Math.round(cssHeight * dpr));
		if (canvas.width !== backingW || canvas.height !== backingH) {
			canvas.width = backingW;
			canvas.height = backingH;
		}
		return { cssWidth, cssHeight, dpr };
	}

	screenToWorld(
		screenX: number,
		screenY: number,
		viewport: ViewportSize,
		camera: CameraState
	): Vec2 {
		return [
			(screenX - viewport.cssWidth * 0.5) / camera.zoom + camera.x,
			(screenY - viewport.cssHeight * 0.5) / camera.zoom + camera.y
		];
	}

	worldToScreen(wx: number, wy: number, viewport: ViewportSize, camera: CameraState): Vec2 {
		return [
			(wx - camera.x) * camera.zoom + viewport.cssWidth * 0.5,
			(wy - camera.y) * camera.zoom + viewport.cssHeight * 0.5
		];
	}

	drawingArea(viewport: ViewportSize, insets?: Partial<MapInsets>) {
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

	fitBounds(
		bounds: [number, number, number, number],
		viewport: ViewportSize,
		insets?: Partial<MapInsets>
	): CameraState {
		const [minX, minY, maxX, maxY] = bounds;
		const bw = Math.max(120, maxX - minX);
		const bh = Math.max(120, maxY - minY);
		const { availW, availH, padLeft, padRight, padTop, padBottom } = this.drawingArea(
			viewport,
			insets
		);
		const zoom = Math.min(availW / bw, availH / bh, 1.75);
		const shiftScreenX = (padLeft - padRight) * 0.5;
		return {
			x: (minX + maxX) * 0.5 - shiftScreenX / zoom,
			y: (minY + maxY) * 0.5 - ((padTop - padBottom) * 0.5) / zoom,
			zoom
		};
	}

	hitTestNode(
		screenX: number,
		screenY: number,
		viewport: ViewportSize,
		camera: CameraState,
		state: MapRenderState,
		coarsePointer = false
	): PositionedNode | null {
		const scene = this.scene;
		if (!scene) return null;
		const now = performance.now();
		const [wx, wy] = this.screenToWorld(screenX, screenY, viewport, camera);
		const slop = 7 / camera.zoom;
		const minHitRadius = coarsePointer ? 22 / camera.zoom : 0;
		const markScale = dotScale(scene, camera.zoom);

		let best: PositionedNode | null = null;
		let bestD2 = Number.POSITIVE_INFINITY;
		for (const node of scene.nodes) {
			if (state.hiddenNodeIds.has(node.id)) continue;
			const [nx, ny] = this.morphActive
				? this.getNodePosition(node, now)
				: this.positions.get(node.id)!;
			const r = Math.max(
				screenRadius(node, camera.zoom, markScale) / camera.zoom + slop,
				minHitRadius
			);
			const dx = wx - nx;
			const dy = wy - ny;
			const d2 = dx * dx + dy * dy;
			if (d2 <= r * r && d2 < bestD2) {
				bestD2 = d2;
				best = node;
			}
		}
		return best;
	}

	private getGrainPattern(ctx: CanvasRenderingContext2D, theme: ThemeMode): CanvasPattern | null {
		if (theme === 'dark' && this.grainPatternDark) return this.grainPatternDark;
		if (theme === 'light' && this.grainPatternLight) return this.grainPatternLight;

		const tile = document.createElement('canvas');
		tile.width = 256;
		tile.height = 256;
		const tctx = tile.getContext('2d');
		if (!tctx) return null;

		const tokens = getCanvasTokens(theme);
		tctx.fillStyle = tokens.grainColor;
		let s = 1337;
		for (let i = 0; i < 820; i += 1) {
			s = (Math.imul(s ^ (s >>> 15), 2246822507) + 3266489909) >>> 0;
			const x = s & 255;
			s = (Math.imul(s ^ (s >>> 13), 3266489909) + 668265263) >>> 0;
			const y = s & 255;
			tctx.fillRect(x, y, 1, 1);
		}
		const pat = ctx.createPattern(tile, 'repeat');
		if (theme === 'dark') this.grainPatternDark = pat;
		else this.grainPatternLight = pat;
		return pat;
	}

	// Exact settled image, before the application paints diagnostics. The live
	// badge map is mutable, so never let a focused draw clear this snapshot.
	private ordinary:
		| (SnapshotKey & {
				surface: HTMLCanvasElement;
				camera: CameraState;
				dpr: number;
				badges: Map<string, [number, number, number, number]>;
				renderedWorkers: RenderedWorkerLabel[];
				renderedHulls: RenderedHullHeading[];
		  })
		| null = null;

	private focusIndex: FocusIndex | null = null;
	private focusLayer:
		| (SnapshotKey & {
				surface: HTMLCanvasElement;
				camera: CameraState;
				dpr: number;
		  })
		| null = null;

	invalidateImages() {
		this.focusLayer = null;
		this.ordinary = null;
		this.invalidateMotion();
	}

	// Retain a few original rasters for nearby camera positions. Never
	// resample a preview. Hit regions travel with their corresponding raster.
	private motion: Array<{
		surface: HTMLCanvasElement;
		badges: Map<string, [number, number, number, number]>;
		renderedWorkers: RenderedWorkerLabel[];
		renderedHulls: RenderedHullHeading[];
		camera: CameraState;
		key: SnapshotKey;
		hoveredNodeId: string | null;
		selectedNodeId: string | null;
		isolatedNodeId: string | null;
		ghostedNodeIds: ReadonlySet<string>;
		highlightedNodeIds: ReadonlySet<string> | null;
		searchMatchIds: ReadonlySet<string> | null;
		focusedNodeId: string | null;
		level: number;
		width: number;
		height: number;
		dpr: number;
	}> = [];

	invalidateMotion() {
		for (const frame of this.motion) frame.level = -1;
	}

	render(
		canvas: HTMLCanvasElement,
		camera: CameraState,
		state: MapRenderState,
		nowMs = performance.now(),
		moving = false
	): void {
		const ctx = canvas.getContext('2d', { alpha: false });
		if (!ctx) return;
		const dpr = window.devicePixelRatio || 1;
		const { width, height } = canvas;
		const cssWidth = width / dpr,
			cssHeight = height / dpr;
		const scene = this.scene;
		const dense = scene && scene.nodes.length > 600;
		// Trade some backing resolution for more travel between redraws.
		// Keep all geometry and label decisions in CSS pixels.
		const raster = dense ? Math.min(dpr, 1.25) : dpr;
		const pad = dense ? Math.min(400, Math.max(cssWidth, cssHeight) * 0.32) : 112;
		const bufferWidth = Math.ceil((cssWidth + 2 * pad) * raster);
		const bufferHeight = Math.ceil((cssHeight + 2 * pad) * raster);
		const layer = this.focusLayer;
		if (
			layer &&
			(moving ||
				layer.surface.width !== width ||
				layer.surface.height !== height ||
				layer.dpr !== dpr ||
				!sameSnapshotKey(layer, state) ||
				layer.camera.x !== camera.x ||
				layer.camera.y !== camera.y ||
				layer.camera.zoom !== camera.zoom)
		)
			this.focusLayer = null;
		const savedView = this.ordinary;
		if (
			savedView &&
			(savedView.surface.width !== width ||
				savedView.surface.height !== height ||
				savedView.dpr !== dpr ||
				!sameSnapshotKey(savedView, state))
		)
			this.ordinary = null;
		const last = this.motion[0];
		if (last && (last.width !== width || last.height !== height || last.dpr !== dpr)) {
			this.motion.length = 0;
		}
		const focusedNodeId = state.focusedNodeId ?? null;
		if (moving && dense) {
			// Draw large maps fresh while they move, without the finest detail.
			// The settled redraw puts it back.
			this.morphActive = false;
			this.badges = new Map();
			this.draw(ctx, { cssWidth, cssHeight, dpr }, camera, state, nowMs, false, undefined, true);
			return;
		}
		if (
			!moving ||
			!scene ||
			(scene.nodes.length <= 600 && dpr <= 1) ||
			this.isAnimating(nowMs) ||
			bufferWidth * bufferHeight > CACHE_PIXELS
		) {
			const settled =
				dense &&
				!moving &&
				!this.isAnimating(nowMs) &&
				width > 0 &&
				height > 0 &&
				width * height <= CACHE_PIXELS &&
				!state.isolatedNodeId &&
				!state.highlightedNodeIds &&
				!state.searchMatchIds &&
				!focusedNodeId;
			const focal = state.hoveredNodeId ?? state.selectedNodeId;
			const retain = settled && !focal;
			const view = this.ordinary;
			if (
				retain &&
				view &&
				view.camera.x === camera.x &&
				view.camera.y === camera.y &&
				view.camera.zoom === camera.zoom
			) {
				ctx.setTransform(1, 0, 0, 1, 0, 0);
				ctx.drawImage(view.surface, 0, 0);
				ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
				this.badges = new Map(view.badges);
				this.renderedWorkers = view.renderedWorkers;
				this.renderedHulls = view.renderedHulls;
				return;
			}
			if (!dense) this.invalidateMotion();
			if (this.motion.length) this.badges = new Map();
			if (!scene || (!dense && dpr <= 1)) this.motion.length = 0;
			const viewport = { cssWidth, cssHeight, dpr };
			if (
				settled &&
				focal &&
				2 * width * height <= CACHE_PIXELS &&
				this.nodeById.has(focal) &&
				(!state.selectedNodeId || this.nodeById.has(state.selectedNodeId))
			) {
				if (!this.focusIndex && scene.edges.every((edge) => edge.points.length >= 2)) {
					this.focusIndex = new FocusIndex(scene);
				}
				if (this.focusIndex) {
					const built = !this.focusLayer;
					if (built) {
						// Reserve both native images. Keep the ordinary view available on exit.
						const slots = Math.floor(
							(CACHE_PIXELS - 2 * width * height) / (bufferWidth * bufferHeight)
						);
						if (this.motion.length > slots) this.motion.length = slots;
						const surface = document.createElement('canvas');
						surface.width = width;
						surface.height = height;
						const base = surface.getContext('2d', { alpha: false });
						if (base) {
							this.draw(base, viewport, camera, state, nowMs, false, 'background');
							this.focusLayer = {
								surface,
								camera: { ...camera },
								dpr,
								...snapshotKey(state)
							};
						}
					}
					if (this.focusLayer) {
						const region = this.focusIndex.region(focal, state.selectedNodeId, viewport, camera);
						ctx.setTransform(1, 0, 0, 1, 0, 0);
						ctx.drawImage(this.focusLayer.surface, 0, 0);
						this.draw(ctx, viewport, camera, state, nowMs, false, region);
						return;
					}
				}
			}
			this.draw(ctx, viewport, camera, state, nowMs);
			if (retain) {
				const reserved = (this.focusLayer ? 2 : 1) * width * height;
				const slots = Math.floor((CACHE_PIXELS - reserved) / (bufferWidth * bufferHeight));
				if (this.motion.length > slots) this.motion.length = slots;
				const surface = view?.surface ?? document.createElement('canvas');
				if (!view) {
					surface.width = width;
					surface.height = height;
				}
				const snapshot = surface.getContext('2d', { alpha: false });
				if (snapshot) {
					snapshot.drawImage(canvas, 0, 0);
					this.ordinary = {
						surface,
						camera: { ...camera },
						dpr,
						badges: new Map(this.badges),
						renderedWorkers: [...this.renderedWorkers],
						renderedHulls: [...this.renderedHulls],
						...snapshotKey(state)
					};
				}
			}
			return;
		}
		const [left, top, right, bottom] = scene.bounds;
		const spacing = camera.zoom * Math.sqrt(((right - left) * (bottom - top)) / scene.nodes.length);
		const level = (spacing < 32 ? 0 : spacing < 45 ? 1 : 2) + (camera.zoom >= 1.35 ? 3 : 0);
		const ratio = dpr / raster;
		const frames = this.motion;
		// Share the previous 16 MP ceiling across all retained images.
		const pixels = bufferWidth * bufferHeight;
		if (pixels + width * height > CACHE_PIXELS) this.ordinary = null;
		const available = CACHE_PIXELS - (this.ordinary ? width * height : 0);
		const limit = dense ? Math.min(4, Math.floor(available / pixels)) : 1;
		if (frames.length > limit) frames.length = limit;
		ctx.setTransform(1, 0, 0, 1, 0, 0);
		for (let i = 0; i < frames.length; i++) {
			const saved = frames[i]!;
			if (
				saved.level !== level ||
				!sameSnapshotKey(saved.key, state) ||
				saved.hoveredNodeId !== state.hoveredNodeId ||
				saved.selectedNodeId !== state.selectedNodeId ||
				saved.isolatedNodeId !== state.isolatedNodeId ||
				saved.ghostedNodeIds !== state.ghostedNodeIds ||
				saved.highlightedNodeIds !== state.highlightedNodeIds ||
				saved.searchMatchIds !== state.searchMatchIds ||
				saved.focusedNodeId !== focusedNodeId
			)
				continue;
			const origin = saved.camera;
			const zoomChange = camera.zoom / origin.zoom;
			if (zoomChange < (dense ? 0.65 : 0.85) || zoomChange > (dense ? 1.55 : 1.18)) continue;
			const scale = ratio * zoomChange;
			const w = saved.surface.width * scale;
			const h = saved.surface.height * scale;
			const x = (width - w) / 2 + (origin.x - camera.x) * camera.zoom * dpr;
			const y = (height - h) / 2 + (origin.y - camera.y) * camera.zoom * dpr;
			if (x > 0 || y > 0 || x + w < width || y + h < height) continue;
			if (i) {
				frames.splice(i, 1);
				frames.unshift(saved);
			}
			this.badges = saved.badges;
			this.renderedWorkers = saved.renderedWorkers;
			this.renderedHulls = saved.renderedHulls;
			ctx.drawImage(saved.surface, x, y, w, h);
			ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
			return;
		}

		const spare = frames.findIndex((frame) => frame.level < 0);
		const recycled =
			spare >= 0 ? frames.splice(spare, 1)[0] : frames.length >= limit ? frames.pop() : undefined;
		const surface = recycled?.surface ?? document.createElement('canvas');
		if (surface.width !== bufferWidth) surface.width = bufferWidth;
		if (surface.height !== bufferHeight) surface.height = bufferHeight;
		const buffer = surface.getContext('2d', { alpha: false });
		if (!buffer) return this.render(canvas, camera, state, nowMs, false);
		this.badges = recycled?.badges ?? new Map();
		this.draw(
			buffer,
			{ cssWidth: surface.width / raster, cssHeight: surface.height / raster, dpr: raster },
			camera,
			state,
			nowMs
		);
		frames.unshift({
			surface,
			badges: this.badges,
			renderedWorkers: [...this.renderedWorkers],
			renderedHulls: [...this.renderedHulls],
			camera: { ...camera },
			key: snapshotKey(state),
			level,
			width,
			height,
			dpr,
			hoveredNodeId: state.hoveredNodeId,
			selectedNodeId: state.selectedNodeId,
			isolatedNodeId: state.isolatedNodeId,
			ghostedNodeIds: state.ghostedNodeIds,
			highlightedNodeIds: state.highlightedNodeIds,
			searchMatchIds: state.searchMatchIds,
			focusedNodeId
		});
		const w = surface.width * ratio,
			h = surface.height * ratio;
		ctx.drawImage(surface, (width - w) / 2, (height - h) / 2, w, h);
		ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
	}

	renderToOffscreenCanvas(
		viewport: ViewportSize,
		camera: CameraState,
		state: MapRenderState,
		scale = 1
	): HTMLCanvasElement | null {
		const off = document.createElement('canvas');
		off.width = Math.max(1, Math.round(viewport.cssWidth * scale));
		off.height = Math.max(1, Math.round(viewport.cssHeight * scale));
		const ctx = off.getContext('2d', { alpha: false });
		if (!ctx) return null;
		const liveBadges = this.badges;
		const liveWorkers = this.renderedWorkers;
		const liveHulls = this.renderedHulls;
		this.badges = new Map();
		try {
			this.draw(
				ctx,
				{ cssWidth: viewport.cssWidth, cssHeight: viewport.cssHeight, dpr: scale },
				camera,
				state,
				performance.now(),
				true
			);
		} finally {
			this.badges = liveBadges;
			this.renderedWorkers = liveWorkers;
			this.renderedHulls = liveHulls;
		}
		return off;
	}

	private draw(
		ctx: CanvasRenderingContext2D,
		viewport: ViewportSize,
		camera: CameraState,
		state: MapRenderState,
		nowMs: number,
		exporting = false,
		pass?: 'background' | FocusRegion,
		moving = false
	): void {
		const { cssWidth, cssHeight, dpr } = viewport;
		const tokens = getCanvasTokens(state.theme);
		const background = pass === 'background';
		const region = pass && pass !== 'background' ? pass : null;
		const worldTransform = () => {
			ctx.translate(cssWidth * 0.5, cssHeight * 0.5);
			ctx.scale(camera.zoom, camera.zoom);
			ctx.translate(-camera.x, -camera.y);
		};

		ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		ctx.globalAlpha = 1;
		if (region) {
			// Repaint from paper inside the clip: translucent strokes, unrelated
			// worker knockouts and overlapping marks keep their original order.
			ctx.save();
			worldTransform();
			region.clip(ctx);
			ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		}
		ctx.fillStyle = tokens.paper;
		ctx.fillRect(0, 0, cssWidth, cssHeight);

		const grain = this.getGrainPattern(ctx, state.theme);
		if (grain) {
			ctx.save();
			ctx.fillStyle = grain;
			ctx.fillRect(0, 0, cssWidth, cssHeight);
			ctx.restore();
		}

		const scene = this.scene;
		if (!scene) {
			if (!background) {
				this.renderedWorkers = [];
				this.renderedHulls = [];
			}
			return;
		}

		const morphT = this.getMorphProgress(nowMs);
		const inTransit = morphT < 0.995;
		const hullAlpha = inTransit ? clamp((morphT - 0.32) / 0.68, 0, 1) : 1;
		const z = camera.zoom;
		const invZ = 1 / z;
		const nodeCount = scene.nodes.length;
		const isCampusOrLarger = nodeCount > 350;
		const isMetropolis = nodeCount > 600;

		// World-space viewport frustum (padded) for 60fps culling on 2,000-worker worksites
		const padWorld = 72 * invZ;
		const viewX0 = camera.x - cssWidth * 0.5 * invZ - padWorld;
		const viewX1 = camera.x + cssWidth * 0.5 * invZ + padWorld;
		const viewY0 = camera.y - cssHeight * 0.5 * invZ - padWorld;
		const viewY1 = camera.y + cssHeight * 0.5 * invZ + padWorld;
		const inView = (x: number, y: number): boolean =>
			x >= viewX0 && x <= viewX1 && y >= viewY0 && y <= viewY1;

		// Semantic zoom LOD factor (0 at full-campus overview -> 1 when zoomed in to read individuals)
		const detailLod = isCampusOrLarger ? clamp((z - 0.36) / 0.52, 0, 1) : 1;

		const posMap = this.morphActive ? new Map<string, Vec2>() : this.positions;
		if (this.morphActive) {
			for (const node of scene.nodes) posMap.set(node.id, this.getNodePosition(node, nowMs));
		}

		const isolateId = state.isolatedNodeId;
		const hoverOrSelectId = !isolateId ? (state.hoveredNodeId ?? state.selectedNodeId) : null;
		const focalId = isolateId ?? hoverOrSelectId;

		const deg1 = new Set<string>();
		// The background uses the ordinary focus palette, with no emphasized
		// neighbors, elevated ties or rings. It is independent of the focal ID.
		// In Isolate mode, obey Wobble's hiddenNodeIds / ghostedNodeIds directly
		// instead of running the lab's own 2-hop dimming logic.
		if (focalId && !background) {
			deg1.add(focalId);
			const n1s = this.adj.get(focalId);
			if (n1s) {
				for (const n1 of n1s) {
					if (state.hiddenNodeIds.has(n1)) continue;
					if (isolateId && state.ghostedNodeIds.has(n1)) continue;
					deg1.add(n1);
				}
			}
		}

		const hiddenEdges = state.hiddenEdgeSet;
		const isHiddenEdge = (edge: RoutedEdge): boolean =>
			state.hiddenNodeIds.has(edge.source) ||
			state.hiddenNodeIds.has(edge.target) ||
			(hiddenEdges !== undefined && hiddenEdges.has(edgeKey(edge.source, edge.target)));

		const activeSpotlight =
			isolateId !== null ||
			hoverOrSelectId !== null ||
			state.highlightedNodeIds !== null ||
			state.searchMatchIds !== null;

		ctx.save();
		worldTransform();

		// ------------------------------------------------------------------------
		// LAYER 1A: ASTROLABE COMPASS ORBIT RINGS (Free Mode only)
		// ------------------------------------------------------------------------
		if (hullAlpha > 0.05 && scene.guide_rings.length > 0) {
			ctx.save();
			const ringAlpha = hullAlpha * (activeSpotlight ? 0.35 : 0.85);
			for (const ring of scene.guide_rings) {
				ctx.beginPath();
				ctx.arc(0, 0, ring.radius, 0, Math.PI * 2);
				ctx.strokeStyle = tokens.rule;
				ctx.globalAlpha = ringAlpha;
				ctx.lineWidth = 0.9 * invZ;
				if (ring.is_dashed) ctx.setLineDash([4 * invZ, 4 * invZ]);
				else ctx.setLineDash([]);
				ctx.stroke();

				// Whisper-quiet archival orbit index label tucked at top 12 o'clock azimuth
				if (ring.is_dashed) {
					ctx.setLineDash([]);
					ctx.font = `500 ${11 * invZ}px system-ui, sans-serif`;
					ctx.textAlign = 'center';
					ctx.textBaseline = 'middle';
					ctx.strokeStyle = tokens.paper;
					ctx.lineWidth = 3 * invZ;
					ctx.globalAlpha = ringAlpha * 0.85;
					ctx.strokeText(ring.label, 0, -ring.radius);
					ctx.fillStyle = tokens.ink2;
					ctx.fillText(ring.label, 0, -ring.radius);
				}
			}
			ctx.restore();
		}

		// ------------------------------------------------------------------------
		// LAYER 1B: ARCHITECTURAL PAPER WELLS & SUB-ROOMS (Grouped / Sub-grouped)
		// ------------------------------------------------------------------------
		const freeWeight = freeOverview(scene, z);
		const markScale = dotScale(scene, z);
		const free = scene.config.grouping_keys.length === 0;
		const topHulls = scene.hulls.filter((h) => h.depth === 0);
		const subHulls = scene.hulls.filter((h) => h.depth === 1);

		this.badges.clear();
		// Approximate available screen space per worker, independent of device pixel ratio.
		const [left, top, right, bottom] = scene.bounds;
		const spacing = z * Math.sqrt(((right - left) * (bottom - top)) / Math.max(1, nodeCount));
		const overview = spacing < 32 && topHulls.length > 0 && scene.config.grouping_keys.length > 0;

		if (hullAlpha > 0.01) {
			for (const hull of topHulls) {
				if (
					hull.is_isolate_shelf &&
					state.hiddenNodeIds.size &&
					hull.member_ids.every((id) => state.hiddenNodeIds.has(id))
				)
					continue;
				const wellOpacity = activeSpotlight ? 0.52 : 1.0;

				ctx.save();
				ctx.globalAlpha = hullAlpha * wellOpacity;
				const path = this.paths.get(hull.polygon, 'polygon');

				if (hull.is_isolate_shelf) {
					ctx.fillStyle = tokens.inset;
					ctx.globalAlpha = hullAlpha * wellOpacity * 0.65;
					ctx.fill(path);
					ctx.globalAlpha = hullAlpha * wellOpacity * 0.85;
					ctx.strokeStyle = tokens.rule;
					ctx.lineWidth = 1.0 * invZ;
					ctx.setLineDash([4 * invZ, 4 * invZ]);
					ctx.stroke(path);
				} else {
					ctx.fillStyle = tokens.inset;
					ctx.fill(path);

					// Subtle recessed top-edge paper bevel
					ctx.strokeStyle = tokens.rule;
					ctx.lineWidth = invZ;
					ctx.stroke(path);
				}
				ctx.restore();
			}

			// Deeper nested architectural sub-rooms (zero outline per Wobble spec)
			for (const sub of subHulls) {
				ctx.save();
				ctx.globalAlpha = hullAlpha * (activeSpotlight ? 0.48 : 1.0);
				const path = this.paths.get(sub.polygon, 'polygon');
				ctx.fillStyle = tokens.chip;
				ctx.fill(path);
				ctx.restore();
			}
		}

		// ------------------------------------------------------------------------
		// LAYER 2: ISOLATE 2-HOP ORBIT INDICATOR
		// ------------------------------------------------------------------------
		if (isolateId) {
			const fNode = this.nodeById.get(isolateId);
			if (fNode && !state.hiddenNodeIds.has(isolateId)) {
				const [fx, fy] = posMap.get(isolateId)!;
				const fr = screenRadius(fNode, z, markScale) * invZ;
				ctx.save();
				ctx.beginPath();
				ctx.arc(fx, fy, fr + 14 * invZ, 0, Math.PI * 2);
				ctx.strokeStyle = tokens.ink3;
				ctx.globalAlpha = 0.28;
				ctx.lineWidth = 1.0 * invZ;
				ctx.setLineDash([3 * invZ, 3 * invZ]);
				ctx.stroke();
				ctx.restore();
			}
		}

		// ------------------------------------------------------------------------
		// LAYER 3: RELATIONSHIPS (Pure Achromatic Ink — Parallel tracks and direct ties)
		// ------------------------------------------------------------------------
		const intraEdges: RoutedEdge[] = [];
		const bridgeEdges: RoutedEdge[] = [];
		const elevatedEdges: RoutedEdge[] = [];
		// Record only painted edges. A filtered or suppressed tie must never leave a stub.
		const terminals = new Map<
			string,
			Array<{ edge: RoutedEdge; ink: string; width: number; opacity: number }>
		>();
		const remember = (edge: RoutedEdge) => {
			const terminal = {
				edge,
				ink: String(ctx.strokeStyle),
				width: ctx.lineWidth,
				opacity: ctx.globalAlpha
			};
			for (const id of [edge.source, edge.target]) {
				const ends = terminals.get(id);
				if (ends) ends.push(terminal);
				else terminals.set(id, [terminal]);
			}
		};

		for (const edge of scene.edges) {
			if (isHiddenEdge(edge)) continue;
			if (region && !region.includes(edge)) continue;
			const isFocalDirect =
				!background && focalId !== null && (edge.source === focalId || edge.target === focalId);
			if (isFocalDirect) {
				elevatedEdges.push(edge);
			} else if (edge.is_cross_group) {
				bridgeEdges.push(edge);
			} else {
				intraEdges.push(edge);
			}
		}

		// A neutral stroke always represents one relationship. Structural
		// contrast fades continuously as individual workers become legible.
		const progress = clamp((z - 0.35) / 0.85, 0, 1);
		const detail = progress * progress * (3 - 2 * progress);
		const restInk = (alpha: number) => {
			const normal = alpha + (0.34 - alpha) * detail;
			// Compress the contrast range where long lines stack in Free.
			const light = 0.16 + (alpha - 0.18) * 0.46;
			return normal + (light - normal) * freeWeight;
		};
		const tieInk = (edge: RoutedEdge) => {
			if (!activeSpotlight) return restInk(edge.overview_alpha);
			return this.edgeRestAlpha(edge, state, focalId, isolateId, restInk);
		};
		const edgeInView = (edge: RoutedEdge): boolean => {
			const p0 = posMap.get(edge.source);
			const p1 = posMap.get(edge.target);
			if (!p0 || !p1) return false;
			return (
				Math.max(p0[0], p1[0]) >= viewX0 &&
				Math.min(p0[0], p1[0]) <= viewX1 &&
				Math.max(p0[1], p1[1]) >= viewY0 &&
				Math.min(p0[1], p1[1]) <= viewY1
			);
		};

		ctx.save();
		ctx.lineCap = 'round';
		ctx.lineJoin = 'round';
		ctx.strokeStyle = tokens.tie;
		ctx.lineWidth = ordinaryWidth(freeWeight) * invZ;
		for (const edge of intraEdges) {
			if (isCampusOrLarger && !edgeInView(edge)) continue;
			ctx.globalAlpha = tieInk(edge);
			remember(edge);
			this.strokeDynamicEdge(ctx, edge, posMap, morphT);
		}
		ctx.restore();

		// Keep the solved portals until the individual paths have room to unfold.
		const hasConcourses = scene.concourses.length > 0 && !inTransit && z < 1.35;

		const badgeLabels = new Map<string, string>();
		if (hasConcourses) {
			const concAlpha =
				focalId !== null
					? 0.22
					: state.searchMatchIds !== null || state.highlightedNodeIds !== null
						? 0.24
						: 1;

			// Stroke all branches together so shared segments have uniform weight.
			ctx.save();
			ctx.lineCap = 'round';
			ctx.lineJoin = 'round';
			ctx.strokeStyle = tokens.tie;
			ctx.lineWidth = ordinaryWidth(freeWeight) * invZ;
			ctx.globalAlpha = activeSpotlight ? (isolateId ? 0.22 : 0.1) : restInk(0.46);
			ctx.beginPath();
			for (const edge of bridgeEdges) {
				const points = edge.points;
				if (points.length < 12) continue;
				remember(edge);
				// The engine samples five segments on each side of the shared path.
				for (const source of [true, false]) {
					const at = (i: number) => points[source ? i : points.length - 1 - i]!;
					ctx.moveTo(...at(0));
					for (let i = 1; i <= 5; i++) ctx.lineTo(...at(i));
				}
			}
			ctx.stroke();
			ctx.restore();

			const sortedConcourses = scene.concourses
				.map((conc) => {
					const bridge_count = conc.edge_indices.filter((i) => {
						const edge = scene.edges[i]!;
						return !isHiddenEdge(edge);
					}).length;
					return { ...conc, bridge_count };
				})
				.filter((c) => c.bridge_count > 0)
				.sort((a, b) => a.bridge_count - b.bridge_count);

			ctx.save();
			ctx.lineCap = 'round';
			ctx.lineJoin = 'round';
			for (const conc of sortedConcourses) {
				if (conc.spine.length < 2) continue;
				const width = trunkWidth(conc.bridge_count) * invZ;
				const path = this.paths.get(conc.spine);
				ctx.globalAlpha = concAlpha;
				ctx.strokeStyle = tokens.paper;
				ctx.lineWidth = width + 2 * invZ;
				ctx.stroke(path);
				ctx.globalAlpha = concAlpha * (conc.bridge_count > 1 ? 0.68 : restInk(0.46));
				ctx.strokeStyle = tokens.tie;
				ctx.lineWidth = width;
				ctx.stroke(path);
				if (conc.bridge_count > 1) {
					// Square junctions distinguish shared terminals from people.
					const half = width / 2 + 1.1 * invZ;
					ctx.fillStyle = tokens.ink2;
					for (const [x, y] of [conc.portal_a, conc.portal_b]) {
						ctx.fillRect(x - half, y - half, half * 2, half * 2);
					}
				}
			}

			if (!activeSpotlight) {
				ctx.textAlign = 'center';
				ctx.textBaseline = 'middle';
				ctx.lineJoin = 'round';
				const badgeFontPx = 11 * invZ;
				ctx.font = `600 ${badgeFontPx}px "Roboto Mono", ui-monospace, monospace`;
				const padH = 17 * invZ;

				for (let i = sortedConcourses.length - 1; i >= 0; i -= 1) {
					const conc = sortedConcourses[i]!;
					if (conc.bridge_count < 2) continue;
					const label = String(conc.bridge_count);
					const textW = ctx.measureText(label).width + 11 * invZ;
					const [bx, by] = conc.badge_pos;
					const box: [number, number, number, number] = [
						bx - textW * 0.5,
						by - padH * 0.5,
						bx + textW * 0.5,
						by + padH * 0.5
					];
					let overlaps = false;
					for (const ex of this.badges.values()) {
						if (box[0] < ex[2] && box[2] > ex[0] && box[1] < ex[3] && box[3] > ex[1]) {
							overlaps = true;
							break;
						}
					}
					if (overlaps) continue;

					this.badges.set(conc.id, box);
					badgeLabels.set(conc.id, label);
				}
			}
			ctx.restore();
		} else {
			ctx.save();
			ctx.lineCap = 'round';
			ctx.lineJoin = 'round';
			ctx.lineWidth = ordinaryWidth(freeWeight) * invZ;
			ctx.strokeStyle = tokens.tie;
			for (const edge of bridgeEdges) {
				ctx.globalAlpha = tieInk(edge);
				remember(edge);
				this.strokeDynamicEdge(ctx, edge, posMap, morphT);
			}
			ctx.restore();
		}

		// 3c. Elevated focus ties
		if (elevatedEdges.length > 0) {
			ctx.save();
			ctx.lineCap = 'round';
			ctx.lineJoin = 'round';
			for (const edge of elevatedEdges) {
				const isGhosted =
					isolateId !== null &&
					(state.ghostedNodeIds.has(edge.source) || state.ghostedNodeIds.has(edge.target));
				const w = (isGhosted ? ordinaryWidth(freeWeight) : tieWidth.focus) * invZ;
				if (!isGhosted) {
					ctx.globalAlpha = 0.94;
					ctx.strokeStyle = tokens.paper;
					ctx.lineWidth = w + 2 * invZ;
					this.strokeDynamicEdge(ctx, edge, posMap, morphT);
				}

				ctx.globalAlpha = isGhosted ? GHOSTED_TIE_OPACITY : 0.85;
				ctx.strokeStyle = isGhosted ? tokens.tie : tokens.ink;
				ctx.lineWidth = w;
				remember(edge);
				this.strokeDynamicEdge(ctx, edge, posMap, morphT);
			}
			ctx.restore();
		}

		if (state.cuedEdgeKeys && state.cuedEdgeKeys.size > 0 && !background) {
			ctx.save();
			ctx.lineCap = 'round';
			ctx.lineJoin = 'round';
			const w = tieWidth.focus * invZ;
			for (const edge of scene.edges) {
				if (isHiddenEdge(edge)) continue;
				if (!state.cuedEdgeKeys.has(edgeKey(edge.source, edge.target))) continue;
				ctx.globalAlpha = 0.94;
				ctx.strokeStyle = tokens.paper;
				ctx.lineWidth = w + 2 * invZ;
				this.strokeDynamicEdge(ctx, edge, posMap, morphT);

				ctx.globalAlpha = 0.9;
				ctx.strokeStyle = tokens.ink;
				ctx.lineWidth = w;
				remember(edge);
				this.strokeDynamicEdge(ctx, edge, posMap, morphT);
			}
			ctx.restore();
		}

		// Keep the count and its hit target legible on top of highlighted ties.
		if (badgeLabels.size) {
			ctx.save();
			ctx.font = `600 ${11 * invZ}px "Roboto Mono", ui-monospace, monospace`;
			ctx.textAlign = 'center';
			ctx.textBaseline = 'middle';
			for (const [id, label] of badgeLabels) {
				const [x, y, x1, y1] = this.badges.get(id)!;
				ctx.beginPath();
				ctx.roundRect(x, y, x1 - x, y1 - y, 3 * invZ);
				ctx.fillStyle = tokens.paper;
				ctx.fill();
				ctx.strokeStyle = tokens.tieBridge;
				ctx.lineWidth = invZ;
				ctx.stroke();
				ctx.fillStyle = tokens.ink2;
				ctx.fillText(label, (x + x1) / 2, (y + y1) / 2 + 0.3 * invZ);
			}
			ctx.restore();
		}

		// ------------------------------------------------------------------------
		// LAYER 4: WORKER DOTS (Assessment Color is the ONLY Color on the Map!)
		// ------------------------------------------------------------------------
		const dotBoxes: Array<[number, number, number, number]> = [];
		const useShort = isMetropolis && !exporting && morphT === 1;
		// Only plain, opaque marks can share this paint order. Leave rings,
		// focus, translucent marks, animated layouts and exports on the exact path.
		const batches =
			isMetropolis && !exporting && morphT === 1 && !activeSpotlight && !state.focusedNodeId
				? new WorkerBatches(z, dpr)
				: null;
		const restoreEnds = (id: string, nx: number, ny: number, halo: number, singleHalo: boolean) => {
			const ends = terminals.get(id);
			if (ends) {
				// Once a complex end needs a clip, reuse it for all remaining ends.
				let clipped = false;
				ctx.lineCap = 'butt';
				ctx.lineJoin = 'round';
				for (const end of ends) {
					ctx.globalAlpha = end.opacity;
					ctx.strokeStyle = end.ink;
					ctx.lineWidth = end.width;
					if (!clipped) {
						const q = useShort && this.curves.get(end.edge)?.[end.edge.source === id ? 0 : 1];
						if (q && q.x === nx && q.y === ny) {
							const t = terminalExit(q, halo, end.width);
							if (t) {
								strokeTerminal(ctx, q, t);
								continue;
							}
						}
						// A preceding short stroke may have replaced the current path.
						ctx.save();
						if (!singleHalo || end !== ends[0]) {
							ctx.beginPath();
							ctx.arc(nx, ny, halo, 0, Math.PI * 2);
						}
						ctx.clip();
						clipped = true;
					}
					this.strokeDynamicEdge(ctx, end.edge, posMap, morphT);
				}
				if (clipped) ctx.restore();
			}
		};
		for (const node of scene.nodes) {
			if (state.hiddenNodeIds.has(node.id)) continue;
			const [nx, ny] = posMap.get(node.id)!;
			if (isCampusOrLarger && !inView(nx, ny)) continue;
			const radiusPx = screenRadius(node, z, markScale);
			const r = radiusPx * invZ;
			const extent = r + 1.5 * invZ;
			if (!background) {
				dotBoxes.push([nx - extent, ny - extent, nx + extent, ny + extent]);
			}
			// All workers remain obstacles for the live label pass.
			if (region && !region.intersects(nx - r, ny - r, nx + r, ny + r)) continue;
			const fill = state.colorForAssessment
				? state.colorForAssessment(node.assessment)
				: getAssessmentColor(node.assessment, state.theme);
			const gap = Math.max(0.1, node.mark.space * z - radiusPx);
			const halo = r + Math.min(gap, clamp(radiusPx * 0.23, 0.45, 2.2)) * invZ;
			if (batches) {
				batches.add({
					id: node.id,
					x: nx,
					y: ny,
					r,
					halo,
					fill,
					outline: node.assessment === 'unassessed' && radiusPx >= 3.5
				});
				continue;
			}
			const alpha = this.nodeOpacity(node, state, focalId, isolateId, deg1);
			const isFocused =
				node.id === state.hoveredNodeId ||
				node.id === state.selectedNodeId ||
				node.id === state.isolatedNodeId;
			const isKeyboardFocused = node.id === state.focusedNodeId;

			ctx.save();
			ctx.globalAlpha = alpha;

			if (isFocused && !background) {
				ctx.beginPath();
				ctx.arc(nx, ny, r + 3.8 * invZ, 0, Math.PI * 2);
				ctx.strokeStyle = tokens.ink;
				ctx.lineWidth = 1.7 * invZ;
				ctx.stroke();
			}

			if (isKeyboardFocused && !background) {
				const focusR = r + (isFocused ? 6.5 : 4.8) * invZ;
				ctx.globalAlpha = 1;
				ctx.beginPath();
				ctx.arc(nx, ny, focusR, 0, Math.PI * 2);
				ctx.strokeStyle = tokens.paper;
				ctx.lineWidth = 4.0 * invZ;
				ctx.stroke();
				ctx.beginPath();
				ctx.arc(nx, ny, focusR, 0, Math.PI * 2);
				ctx.strokeStyle = tokens.ink;
				ctx.lineWidth = 2.0 * invZ;
				ctx.stroke();
			}

			ctx.beginPath();
			ctx.arc(nx, ny, halo, 0, Math.PI * 2);
			// Knock out unrelated lines, then restore only real incident geometry
			// inside this disk. This also works during animated changes.
			ctx.globalAlpha = 1;
			ctx.fillStyle = tokens.paper;
			ctx.fill();
			restoreEnds(node.id, nx, ny, halo, true);
			ctx.globalAlpha = alpha;
			ctx.beginPath();
			ctx.arc(nx, ny, r, 0, Math.PI * 2);
			ctx.fillStyle = fill;
			ctx.fill();

			if (node.assessment === 'unassessed' && radiusPx >= 3.5) {
				ctx.strokeStyle = tokens.unassessedOutline;
				ctx.lineWidth = 0.85 * invZ;
				ctx.stroke();
			}

			ctx.restore();
		}

		if (batches) {
			ctx.save();
			for (const batch of batches.layers) {
				ctx.globalAlpha = 1;
				ctx.fillStyle = tokens.paper;
				if (!moving) {
					circles(ctx, batch.marks, 'halo');
					ctx.fill();
				}
				if (!moving) {
					for (const mark of batch.marks) {
						restoreEnds(mark.id, mark.x, mark.y, mark.halo, false);
					}
				}
				ctx.globalAlpha = 1;
				for (const [fill, marks] of batch.colors) {
					ctx.fillStyle = fill;
					circles(ctx, marks, 'r');
					ctx.fill();
				}
				if (batch.outlines.length) {
					ctx.strokeStyle = tokens.unassessedOutline;
					ctx.lineWidth = 0.85 * invZ;
					circles(ctx, batch.outlines, 'r');
					ctx.stroke();
				}
			}
			ctx.restore();
		}

		if (background) {
			ctx.restore();
			return;
		}
		if (region) {
			ctx.restore(); // world transform
			ctx.restore(); // interaction clip
			ctx.save();
			worldTransform();
		}

		// ------------------------------------------------------------------------
		// LAYER 5: REGION HEADINGS (Collision-free & plate-fitted)
		// ------------------------------------------------------------------------
		const nextRenderedHulls: RenderedHullHeading[] = [];
		const nextRenderedWorkers: RenderedWorkerLabel[] = [];
		const drawnHeadingBoxes = [...this.badges.values(), ...dotBoxes];
		if (hullAlpha > 0.05) {
			const headingHits = (b: [number, number, number, number]): boolean => {
				for (const ex of drawnHeadingBoxes) {
					if (b[0] < ex[2] && b[2] > ex[0] && b[1] < ex[3] && b[3] > ex[1]) return true;
				}
				return false;
			};

			const orderedHulls = overview ? topHulls : [...topHulls, ...subHulls];
			for (const hull of orderedHulls) {
				if (hull.is_community) continue;
				const isTop = hull.depth === 0;
				// On Metropolis (2,000-worker) overview, hold sub-room stamps until zoomed into a division
				if (!isTop && isMetropolis && detailLod < 0.35) continue;

				let hx0 = Infinity;
				let hx1 = -Infinity;
				let hy0 = Infinity;
				let hy1 = -Infinity;
				for (const p of hull.polygon) {
					const px = p[0];
					const py = p[1];
					if (px < hx0) hx0 = px;
					if (px > hx1) hx1 = px;
					if (py < hy0) hy0 = py;
					if (py > hy1) hy1 = py;
				}
				const plateW = Number.isFinite(hx0) ? Math.max(24, hx1 - hx0) : 400;
				const plateH = Number.isFinite(hy0) ? Math.max(20, hy1 - hy0) : 200;

				if (!isTop && (plateW * z < 56 || plateH * z < 26)) continue;

				let fontPx = hull.is_isolate_shelf ? 12 : isTop ? 14 : 10.5;
				const shown = state.hiddenNodeIds.size
					? hull.member_ids.reduce((n, id) => n + Number(!state.hiddenNodeIds.has(id)), 0)
					: hull.member_count;
				if (!shown && hull.is_isolate_shelf) continue;
				let countText = ` · ${shown}`;
				let nameText = hull.label;
				if (hull.is_isolate_shelf) {
					nameText = state.unconnectedLabel ?? hull.label;
				} else if (hull.depth === 0) {
					nameText = state.primaryLabels?.get(hull.attribute_value) ?? hull.label;
				} else if (hull.depth === 1) {
					nameText = state.secondaryLabels?.get(hull.attribute_value) ?? hull.label;
				}

				ctx.save();
				ctx.textBaseline = 'middle';
				ctx.lineJoin = 'round';
				ctx.font = `${isTop ? 600 : 500} ${fontPx * invZ}px "Public Sans Variable", system-ui, sans-serif`;

				let nameW = ctx.measureText(nameText).width;
				let countW = ctx.measureText(countText).width;
				let totalW = nameW + countW;

				// Top-level headings always stay strictly inside their plate width — step font size down gently
				if (isTop && !hull.is_isolate_shelf) {
					const maxAllowedW = Math.max(40 * invZ, plateW + (overview ? 20 : -4) * invZ);
					if (totalW > maxAllowedW) {
						fontPx = 12;
						ctx.font = `600 ${fontPx * invZ}px "Public Sans Variable", system-ui, sans-serif`;
						nameW = ctx.measureText(nameText).width;
						countW = ctx.measureText(countText).width;
						totalW = nameW + countW;
					}
					if (totalW > maxAllowedW) {
						fontPx = 10.5;
						countText = `·${shown}`;
						ctx.font = `600 ${fontPx * invZ}px "Public Sans Variable", system-ui, sans-serif`;
						nameW = ctx.measureText(nameText).width;
						countW = ctx.measureText(countText).width;
						totalW = nameW + countW;
					}
					if (totalW > maxAllowedW && nameText.length > 4) {
						while (
							nameText.length > 3 &&
							ctx.measureText(`${nameText}…`).width + countW > maxAllowedW
						) {
							nameText = nameText.slice(0, -1).trimEnd();
						}
						nameText = `${nameText}…`;
						nameW = ctx.measureText(nameText).width;
						totalW = nameW + countW;
					}
				} else if (!isTop && totalW > plateW - 12 * invZ) {
					// Sub-room label wider than its sub-room at current zoom -> hide until zoomed in
					ctx.restore();
					continue;
				}

				const padBoxH = fontPx * 0.62 * invZ;
				const padBoxW = 3 * invZ;
				const ax = hull.label_anchor[0];
				const ay = hull.label_anchor[1];

				let startX = ax;
				if (hull.label_align === 'center') startX = ax - totalW * 0.5;
				else if (hull.label_align === 'right') startX = ax - totalW;
				if (isTop && !hull.is_isolate_shelf && Number.isFinite(hx0)) {
					startX =
						totalW > plateW
							? (hx0 + hx1 - totalW) / 2
							: clamp(startX, hx0 + 4 * invZ, Math.max(hx0 + 4 * invZ, hx1 - totalW - 4 * invZ));
				}
				// Keep headings outside busy horizontal routes on multi-row maps.
				const below = hasConcourses && ay > hy1;
				let drawY = !isTop ? ay : below ? hy1 + 13 * invZ : hy0 - 13 * invZ;
				let box: [number, number, number, number] = [
					startX - padBoxW,
					drawY - padBoxH,
					startX + totalW + padBoxW,
					drawY + padBoxH
				];

				if (isTop && headingHits(box)) {
					drawY = below ? hy0 - 13 * invZ : hy1 + 13 * invZ;
					box[1] = drawY - padBoxH;
					box[3] = drawY + padBoxH;
				}
				if (isTop && headingHits(box)) {
					ctx.restore();
					continue;
				}
				if (!isTop && headingHits(box)) {
					const inX = 9 * invZ;
					const inY = 10 * invZ;
					const cands: Array<[number, number]> = [
						[hx0 + inX, hy0 + inY],
						[hx1 - inX - totalW, hy0 + inY],
						[hx0 + inX, hy1 - inY],
						[hx1 - inX - totalW, hy1 - inY]
					];
					let found = false;
					for (const [cx, cy] of cands) {
						const cb: [number, number, number, number] = [
							cx - padBoxW,
							cy - padBoxH,
							cx + totalW + padBoxW,
							cy + padBoxH
						];
						if (!headingHits(cb)) {
							startX = cx;
							drawY = cy;
							box = cb;
							found = true;
							break;
						}
					}
					if (!found) {
						ctx.restore();
						continue;
					}
				}

				drawnHeadingBoxes.push(box);

				const alpha = hullAlpha * (activeSpotlight ? 0.34 : isTop ? 0.94 : 0.82);
				ctx.globalAlpha = alpha;
				ctx.strokeStyle = isTop ? tokens.paper : tokens.chip;
				ctx.lineWidth = 3.2 * invZ;
				ctx.textAlign = 'left';
				ctx.strokeText(nameText, startX, drawY);
				ctx.fillStyle = isTop ? tokens.ink : tokens.ink2;
				ctx.fillText(nameText, startX, drawY);

				ctx.strokeText(countText, startX + nameW, drawY);
				ctx.fillStyle = tokens.ink3;
				ctx.fillText(countText, startX + nameW, drawY);
				ctx.restore();

				nextRenderedHulls.push({
					hullId: hull.id,
					text: nameText,
					countText,
					depth: hull.depth,
					isIsolateShelf: hull.is_isolate_shelf,
					x: startX,
					y: drawY,
					box: [...box],
					alpha
				});
			}
		}

		// ------------------------------------------------------------------------
		// LAYER 6: PUBLIC SANS WORKER LABELS (Live collision-free placement)
		// ------------------------------------------------------------------------
		ctx.save();
		ctx.textBaseline = 'middle';
		ctx.lineJoin = 'round';
		ctx.strokeStyle = tokens.paper;

		interface CandidateLabel {
			lbl: LayoutScene['labels'][number];
			node: PositionedNode;
			alpha: number;
			isFocused: boolean;
			inDeg1: boolean;
			score: number;
		}

		const candidates: CandidateLabel[] = [];
		const showConnectors = !activeSpotlight && spacing < 55 && this.connectorScores.size > 0;
		const namedNetworks = new Set<number>();
		const labelRoutes =
			free && !inTransit ? (this.labelRoutes ??= new LabelRoutes(scene.edges)) : null;
		for (const lbl of scene.labels) {
			const connector = showConnectors ? this.connectorScores.get(lbl.node_id) : undefined;
			const topWorker = !!connector || (overview && this.departmentRanks.get(lbl.node_id) === 0);
			if (overview && !activeSpotlight && !topWorker) continue;
			if (!overview && !topWorker && !activeSpotlight && spacing < 45 && !lbl.is_hub) continue;
			if (state.hiddenNodeIds.has(lbl.node_id)) continue;
			const node = this.nodeById.get(lbl.node_id);
			if (!node) continue;

			const isFocused =
				lbl.node_id === state.hoveredNodeId ||
				lbl.node_id === state.selectedNodeId ||
				lbl.node_id === state.isolatedNodeId ||
				lbl.node_id === state.focusedNodeId;
			const inDeg1 = focalId !== null && deg1.has(lbl.node_id);
			const isGhosted = isolateId !== null && state.ghostedNodeIds.has(lbl.node_id);
			const inSearch = state.searchMatchIds !== null && state.searchMatchIds.has(lbl.node_id);
			const inHighlight =
				state.highlightedNodeIds !== null && state.highlightedNodeIds.has(lbl.node_id);

			let alpha = 0;
			if (isolateId) {
				if (isGhosted) alpha = isFocused ? 0.85 : GHOSTED_LABEL_OPACITY;
				else alpha = 1;
			} else if (hoverOrSelectId) {
				if (isFocused) alpha = 1;
				else if (inDeg1) alpha = 0.94;
				else if (lbl.z_appear <= 0.01 || z >= lbl.z_appear) alpha = 0.16;
			} else if (state.searchMatchIds) {
				if (inSearch) alpha = 1;
				else if (lbl.z_appear <= 0.01) alpha = 0.16;
			} else if (state.highlightedNodeIds) {
				if (
					inHighlight &&
					(lbl.z_appear <= 0.01 ||
						z >= lbl.z_appear ||
						lbl.is_hub ||
						state.highlightedNodeIds.size <= 14)
				) {
					alpha = 1;
				} else if (lbl.z_appear <= 0.01) {
					alpha = 0.18;
				}
			} else if (topWorker || lbl.z_appear <= 0.01) {
				alpha = inTransit ? clamp((morphT - 0.5) / 0.5, 0, 1) : 1;
			} else if (z >= lbl.z_appear) {
				alpha = clamp((z - lbl.z_appear) / (lbl.z_appear * 0.22), 0, 1);
			}
			if (!activeSpotlight && !topWorker) {
				alpha *= clamp((spacing - (lbl.is_hub ? 32 : 45)) / 10, 0, 1);
			}

			if (alpha <= 0.03) continue;

			const score =
				(connector ? 3000 + connector : 0) +
				(isFocused ? 10000 : 0) +
				(inDeg1 ? 4000 : 0) +
				(lbl.is_hub ? 1500 : 0) +
				(node.is_bridge ? 600 : 0) +
				node.degree * 25 +
				alpha * 100;
			candidates.push({ lbl, node, alpha, isFocused, inDeg1, score });
		}

		candidates.sort((a, b) => b.score - a.score);
		// Seed live collision boxes with all drawn region/sub-room headings so worker names never overlap them.
		const drawnBoxes: Array<[number, number, number, number]> = [...drawnHeadingBoxes];
		const boxHits = (b: [number, number, number, number]): boolean => {
			for (const ex of drawnBoxes) {
				if (b[0] < ex[2] && b[2] > ex[0] && b[1] < ex[3] && b[3] > ex[1]) return true;
			}
			return false;
		};

		const pad = 4;
		const insetLeft = Math.max(0, state.insets?.left ?? 0);
		const insetRight = Math.max(0, state.insets?.right ?? 0);
		const insetTop = Math.max(0, state.insets?.top ?? 0);
		const insetBottom = Math.max(0, state.insets?.bottom ?? 0);
		const [drawMinX, drawMinY] = this.screenToWorld(
			insetLeft + pad,
			insetTop + pad,
			viewport,
			camera
		);
		const [drawMaxX, drawMaxY] = this.screenToWorld(
			Math.max(insetLeft + pad + 1, viewport.cssWidth - insetRight - pad),
			Math.max(insetTop + pad + 1, viewport.cssHeight - insetBottom - pad),
			viewport,
			camera
		);
		const fitsDrawable = (b: [number, number, number, number]): boolean =>
			b[0] >= drawMinX && b[2] <= drawMaxX && b[1] >= drawMinY && b[3] <= drawMaxY;

		let namesPlaced = 0;
		for (const c of candidates) {
			const { lbl, node, alpha, isFocused, inDeg1 } = c;
			const network = node.region_id ?? node.community_id;
			const connector = showConnectors && this.connectorScores.has(node.id);
			if (
				connector &&
				(namedNetworks.has(network) || namedNetworks.size >= 8) &&
				(spacing < (lbl.is_hub ? 32 : 45) || z < lbl.z_appear)
			)
				continue;
			const curPos = posMap.get(lbl.node_id)!;
			if (!inView(...curPos)) continue;
			const dx = curPos[0] - node.x;
			const dy = curPos[1] - node.y;
			let lx = lbl.x + dx;
			let ly = lbl.y + dy;
			let align = lbl.align;

			const fontSize = (isFocused ? 12.6 : lbl.is_hub ? 12.0 : 11.4) * invZ;
			const weight = isFocused ? 600 : 500;
			ctx.font = `${weight} ${fontSize}px "Public Sans Variable", system-ui, sans-serif`;
			const textW = ctx.measureText(lbl.text).width + 6 * invZ;
			const textH = 14.5 * invZ;

			const makeBox = (
				ax: number,
				ay: number,
				al: typeof align
			): [number, number, number, number] => {
				if (al === 'left') return [ax, ay - textH * 0.5, ax + textW, ay + textH * 0.5];
				if (al === 'right') return [ax - textW, ay - textH * 0.5, ax, ay + textH * 0.5];
				return [ax - textW * 0.5, ay - textH * 0.5, ax + textW * 0.5, ay + textH * 0.5];
			};

			let box = makeBox(lx, ly, align);
			const gap =
				Math.hypot(lx - curPos[0], ly - curPos[1]) - screenRadius(node, z, markScale) * invZ;
			// Preserve short, checked hub leaders while their anchors still fit.
			let useLeader = !!lbl.leader_to && gap > 7 * invZ && gap <= 27 * invZ;
			// The solver supplies a starting anchor. Recheck the actual text
			// bounds against the displayed routes, including unbundled paths.
			const avoidLines = namesPlaced < 24 || isFocused ? labelRoutes : null;
			const valid =
				!connector &&
				(useLeader || gap <= 14 * invZ) &&
				!boxHits(box) &&
				(isFocused || fitsDrawable(box));
			let best = !valid
				? Infinity
				: avoidLines
					? avoidLines.cost(box, node.id, state.hiddenNodeIds, Infinity, hiddenEdges)
					: 0;
			if (best > 0) {
				const r = screenRadius(node, z, markScale) * invZ + 7 * invZ;
				const alts: Array<[number, number, typeof align]> = [
					[curPos[0] + r, curPos[1], 'left'],
					[curPos[0] - r, curPos[1], 'right'],
					[curPos[0], curPos[1] - r - textH * 0.35, 'center'],
					[curPos[0], curPos[1] + r + textH * 0.35, 'center']
				];
				if (avoidLines) {
					const offset = r * 0.75;
					for (const sign of [-1, 1]) {
						const y = curPos[1] + sign * (offset + textH * 0.35);
						alts.push([curPos[0] + offset, y, 'left'], [curPos[0] - offset, y, 'right']);
					}
				}
				for (const [ax, ay, al] of alts) {
					const altBox = makeBox(ax, ay, al);
					if (boxHits(altBox) || (!isFocused && !fitsDrawable(altBox))) continue;
					const score = avoidLines
						? avoidLines.cost(altBox, node.id, state.hiddenNodeIds, best, hiddenEdges)
						: 0;
					if (score >= best) continue;
					best = score;
					lx = ax;
					ly = ay;
					align = al;
					box = altBox;
					useLeader = false;
					if (!best) break;
				}
				if (!isFocused) {
					if (!Number.isFinite(best)) continue;
					// At fit, let another connector take this slot if a name would
					// obscure its own branch or cut across several unrelated ties.
					if (avoidLines && !activeSpotlight && spacing < 45 && best >= 3) continue;
				}
			}
			namesPlaced++;
			if (connector) namedNetworks.add(network);
			drawnBoxes.push(box);

			if (useLeader) {
				ctx.save();
				ctx.globalAlpha = alpha * 0.55;
				ctx.strokeStyle = tokens.ink3;
				ctx.lineWidth = 1.0 * invZ;
				ctx.setLineDash([2.2 * invZ, 2.5 * invZ]);
				ctx.beginPath();
				const angle = Math.atan2(ly - curPos[1], lx - curPos[0]);
				const radius = screenRadius(node, z, markScale) * invZ + invZ;
				ctx.moveTo(curPos[0] + Math.cos(angle) * radius, curPos[1] + Math.sin(angle) * radius);
				ctx.lineTo(lx, ly);
				ctx.stroke();
				ctx.restore();
			}

			ctx.textAlign = align;
			ctx.globalAlpha = alpha;
			ctx.lineWidth = 3.4 * invZ;
			ctx.strokeStyle = tokens.paper;
			ctx.fillStyle = isFocused || inDeg1 || lbl.is_hub ? tokens.ink : tokens.ink2;

			ctx.strokeText(lbl.text, lx, ly);
			ctx.fillText(lbl.text, lx, ly);

			nextRenderedWorkers.push({
				nodeId: lbl.node_id,
				text: lbl.text,
				x: lx,
				y: ly,
				align,
				box: [...box],
				alpha,
				isFocused
			});
		}
		ctx.restore();

		this.renderedHulls = nextRenderedHulls;
		this.renderedWorkers = nextRenderedWorkers;

		ctx.restore();
	}

	private strokeDynamicEdge(
		ctx: CanvasRenderingContext2D,
		edge: RoutedEdge,
		posMap: Map<string, Vec2>,
		morphT: number
	): void {
		if (morphT >= 1 && edge.points.length >= 2) {
			const curve = edge.points.length === 3 && !edge.is_spline;
			ctx.stroke(this.paths.get(edge.points, curve ? 'curve' : 'line'));
			return;
		}

		// Only interpolated positions and unrouted edges need fresh geometry.
		const pSrc = posMap.get(edge.source);
		const pDst = posMap.get(edge.target);
		if (!pSrc || !pDst) return;

		// Grow the solved bends from the moving chord. The same lane and
		// bend direction survive all the way through the transition.
		const points = edge.points;
		const last = points.length - 1;
		ctx.beginPath();
		ctx.moveTo(...pSrc);
		for (let i = 1; i < last; i++) {
			const t = i / last;
			const a = points[0]!,
				b = points[last]!,
				p = points[i]!;
			const x = pSrc[0] + t * (pDst[0] - pSrc[0]) + morphT * (p[0] - a[0] - t * (b[0] - a[0]));
			const y = pSrc[1] + t * (pDst[1] - pSrc[1]) + morphT * (p[1] - a[1] - t * (b[1] - a[1]));
			if (last === 2 && !edge.is_spline) ctx.quadraticCurveTo(x, y, ...pDst);
			else ctx.lineTo(x, y);
		}
		if (last !== 2 || edge.is_spline) ctx.lineTo(...pDst);
		ctx.stroke();
	}

	private edgeRestAlpha(
		edge: RoutedEdge,
		state: MapRenderState,
		focalId: string | null,
		isolateId: string | null,
		restInk: (alpha: number) => number
	): number {
		if (isolateId) {
			if (state.ghostedNodeIds.has(edge.source) || state.ghostedNodeIds.has(edge.target)) {
				return GHOSTED_TIE_OPACITY;
			}
			return Math.max(restInk(edge.overview_alpha), 0.42);
		}

		if (focalId) return 0.1;

		if (state.searchMatchIds) {
			const hit = state.searchMatchIds.has(edge.source) || state.searchMatchIds.has(edge.target);
			return hit ? 0.55 : 0.09;
		}

		if (state.highlightedNodeIds) {
			const both =
				state.highlightedNodeIds.has(edge.source) && state.highlightedNodeIds.has(edge.target);
			const one =
				state.highlightedNodeIds.has(edge.source) || state.highlightedNodeIds.has(edge.target);
			return both ? 0.72 : one ? 0.24 : 0.09;
		}

		return edge.overview_alpha;
	}

	private nodeOpacity(
		node: PositionedNode,
		state: MapRenderState,
		focalId: string | null,
		isolateId: string | null,
		deg1: Set<string>
	): number {
		if (isolateId) {
			return state.ghostedNodeIds.has(node.id) ? GHOSTED_NODE_OPACITY : 1.0;
		}

		if (focalId) return deg1.has(node.id) ? 1.0 : 0.26;
		if (state.searchMatchIds) return state.searchMatchIds.has(node.id) ? 1.0 : 0.24;
		if (state.highlightedNodeIds) return state.highlightedNodeIds.has(node.id) ? 1.0 : 0.26;
		return 1.0;
	}
}
