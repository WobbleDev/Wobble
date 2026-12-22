export type ScreenRect = {
	left: number;
	top: number;
	right: number;
	bottom: number;
};

export type PanOffset = { dx: number; dy: number };

function overlaps(a: ScreenRect, b: ScreenRect): boolean {
	return a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;
}

function inside(inner: ScreenRect, outer: ScreenRect): boolean {
	return (
		inner.left >= outer.left &&
		inner.right <= outer.right &&
		inner.top >= outer.top &&
		inner.bottom <= outer.bottom
	);
}

function shift(rect: ScreenRect, dx: number, dy: number): ScreenRect {
	return {
		left: rect.left + dx,
		top: rect.top + dy,
		right: rect.right + dx,
		bottom: rect.bottom + dy
	};
}

function expand(rect: ScreenRect, pad: number): ScreenRect {
	return {
		left: rect.left - pad,
		top: rect.top - pad,
		right: rect.right + pad,
		bottom: rect.bottom + pad
	};
}

function compareOffsets(a: PanOffset, b: PanOffset): number {
	const d2a = a.dx * a.dx + a.dy * a.dy;
	const d2b = b.dx * b.dx + b.dy * b.dy;
	if (d2a !== d2b) return d2a - d2b;
	const absYa = Math.abs(a.dy);
	const absYb = Math.abs(b.dy);
	if (absYa !== absYb) return absYa - absYb;
	const absXa = Math.abs(a.dx);
	const absXb = Math.abs(b.dx);
	if (absXa !== absXb) return absXa - absXb;
	if (a.dx !== b.dx) return a.dx - b.dx;
	return a.dy - b.dy;
}

/**
 * Pure translation solver to nudge a selected worker's dot+label rectangle clear
 * of docked overlays and canvas edges with the requested clearance (default 12 px).
 *
 * Tests zero movement first, then edge-aligned x/y offsets against the shrunk
 * canvas and expanded obstacle boundaries. Chooses the smallest squared
 * displacement, breaking ties by least vertical movement, then least horizontal
 * movement, then signed x and y.
 *
 * If the full `target` cannot fit, retries with `dot` alone so the dot stays
 * visible while the full name remains in the dossier.
 */
export function computeDossierPanOffset(input: {
	target: ScreenRect;
	canvas: ScreenRect;
	obstacles: readonly ScreenRect[];
	clearance?: number;
	dot?: ScreenRect;
}): PanOffset | undefined {
	const clearance = input.clearance ?? 12;
	const safeCanvas: ScreenRect = {
		left: input.canvas.left + clearance,
		top: input.canvas.top + clearance,
		right: input.canvas.right - clearance,
		bottom: input.canvas.bottom - clearance
	};
	if (safeCanvas.right <= safeCanvas.left || safeCanvas.bottom <= safeCanvas.top) {
		return undefined;
	}
	const expandedObstacles = input.obstacles.map((rect) => expand(rect, clearance));
	const isClear = (target: ScreenRect, dx: number, dy: number): boolean => {
		const moved = shift(target, dx, dy);
		if (!inside(moved, safeCanvas)) return false;
		return !expandedObstacles.some((obstacle) => overlaps(moved, obstacle));
	};

	const solveFor = (target: ScreenRect): PanOffset | undefined => {
		if (isClear(target, 0, 0)) return { dx: 0, dy: 0 };

		const xs = new Set<number>([0]);
		const ys = new Set<number>([0]);

		xs.add(safeCanvas.left - target.left);
		xs.add(safeCanvas.right - target.right);
		ys.add(safeCanvas.top - target.top);
		ys.add(safeCanvas.bottom - target.bottom);

		for (const obstacle of expandedObstacles) {
			xs.add(obstacle.left - target.right);
			xs.add(obstacle.right - target.left);
			ys.add(obstacle.top - target.bottom);
			ys.add(obstacle.bottom - target.top);
		}

		let best: PanOffset | undefined;
		for (const dx of xs) {
			for (const dy of ys) {
				if (!isClear(target, dx, dy)) continue;
				const candidate = { dx, dy };
				if (!best || compareOffsets(candidate, best) < 0) {
					best = candidate;
				}
			}
		}
		return best;
	};

	return solveFor(input.target) ?? (input.dot ? solveFor(input.dot) : undefined);
}
