import type { CameraState, LayoutScene, RoutedEdge } from '../solver/types.ts';
import type { ViewportSize } from './types.ts';

type Box = [number, number, number, number];

// Control-point bounds contain the entire quadratic, including any bow
// outside the endpoints. Sampled routes include every bend and branch.
function bounds(edge: RoutedEdge): Box {
	let x0 = Infinity,
		y0 = Infinity,
		x1 = -Infinity,
		y1 = -Infinity;
	for (const [x, y] of edge.points) {
		x0 = Math.min(x0, x);
		y0 = Math.min(y0, y);
		x1 = Math.max(x1, x);
		y1 = Math.max(y1, y);
	}
	return [x0, y0, x1, y1];
}

export class FocusIndex {
	private routes = new Map<RoutedEdge, Box>();
	private incident = new Map<string, Box[]>();
	private padding = 0;

	constructor(scene: LayoutScene) {
		for (const node of scene.nodes) {
			this.incident.set(node.id, [[node.x, node.y, node.x, node.y]]);
			// Maximum screenRadius at any zoom, plus focus ring and halo.
			this.padding = Math.max(this.padding, 1.25 * (node.mark?.base ?? node.radius), 5);
		}
		for (const edge of scene.edges) {
			const box = bounds(edge);
			this.routes.set(edge, box);
			for (const id of [edge.source, edge.target]) {
				const boxes = this.incident.get(id)!;
				boxes.push(box);
				// Include neighbors even when a route ends short of its worker.
				const neighbor = this.incident.get(id === edge.source ? edge.target : edge.source)![0]!;
				if (
					neighbor[0] < box[0] ||
					neighbor[0] > box[2] ||
					neighbor[1] < box[1] ||
					neighbor[1] > box[3]
				)
					boxes.push(neighbor);
			}
		}
	}

	region(id: string, selected: string | null, view: ViewportSize, camera: CameraState) {
		const boxes = this.incident.get(id)!;
		const extra = selected && selected !== id ? this.incident.get(selected)![0]! : null;
		return new FocusRegion(
			extra ? [...boxes, extra] : boxes,
			this.routes,
			this.padding + 6,
			view,
			camera
		);
	}
}

export class FocusRegion {
	private boxes: Box[] = [];
	private routes: Map<RoutedEdge, Box>;
	private bleed: number;

	constructor(
		boxes: Box[],
		routes: Map<RoutedEdge, Box>,
		pad: number,
		view: ViewportSize,
		camera: CameraState
	) {
		this.routes = routes;
		const { cssWidth, cssHeight, dpr } = view;
		const scale = dpr * camera.zoom;
		this.bleed = (4 * dpr + 2) / scale;
		const left = camera.x - cssWidth / (2 * camera.zoom);
		const top = camera.y - cssHeight / (2 * camera.zoom);
		const margin = pad * dpr + 2;
		// Bound both the clip complexity and per-edge tests for very large hubs.
		// A single viewport box is equivalent to redrawing the full focused view.
		if (boxes.length > 65) {
			this.boxes.push([left, top, left + cssWidth / camera.zoom, top + cssHeight / camera.zoom]);
			return;
		}
		for (const [x0, y0, x1, y1] of boxes) {
			// Integer backing pixels prevent a soft seam at the redraw boundary.
			const l = Math.max(0, Math.floor((x0 - left) * scale - margin));
			const t = Math.max(0, Math.floor((y0 - top) * scale - margin));
			const r = Math.min(Math.round(cssWidth * dpr), Math.ceil((x1 - left) * scale + margin));
			const b = Math.min(Math.round(cssHeight * dpr), Math.ceil((y1 - top) * scale + margin));
			if (r <= l || b <= t) continue;
			const box: Box = [left + l / scale, top + t / scale, left + r / scale, top + b / scale];
			if (
				!this.boxes.some(
					(a) => a[0] <= box[0] && a[1] <= box[1] && a[2] >= box[2] && a[3] >= box[3]
				)
			) {
				this.boxes.push(box);
			}
		}
	}

	clip(ctx: CanvasRenderingContext2D) {
		ctx.beginPath();
		for (const [x0, y0, x1, y1] of this.boxes) ctx.rect(x0, y0, x1 - x0, y1 - y0);
		ctx.clip();
	}

	intersects(x0: number, y0: number, x1: number, y1: number) {
		const p = this.bleed;
		for (const b of this.boxes) {
			if (x0 <= b[2] + p && x1 >= b[0] - p && y0 <= b[3] + p && y1 >= b[1] - p) return true;
		}
		return false;
	}

	includes(edge: RoutedEdge) {
		const b = this.routes.get(edge)!;
		return this.intersects(b[0], b[1], b[2], b[3]);
	}
}
