import type { Vec2 } from '../solver/types.ts';

export function edgeKey(a: string, b: string): string {
	return a < b ? `${a}::${b}` : `${b}::${a}`;
}

// Points belong to immutable scenes. Keep camera transforms, line widths and
// selection styles out of the paths so every pass can share the same geometry.
export class ScenePaths {
	private paths = new WeakMap<Vec2[], Path2D>();

	get(points: Vec2[], shape: 'line' | 'polygon' | 'curve' = 'line'): Path2D {
		const saved = this.paths.get(points);
		if (saved) return saved;
		const path = new Path2D();
		if (points.length) {
			path.moveTo(...points[0]!);
			if (shape === 'curve') {
				path.quadraticCurveTo(...points[1]!, ...points[2]!);
			} else {
				for (let i = 1; i < points.length; i++) path.lineTo(...points[i]!);
				if (shape === 'polygon') path.closePath();
			}
		}
		this.paths.set(points, path);
		return path;
	}
}

// Endpoint-relative quadratic B(t) = t * (v + t * a). Reversing the
// control points gives the same construction at the other end.
export function prepareTerminal(points: Vec2[], target: boolean) {
	if (points.length !== 3) return null;
	const [x, y] = points[target ? 2 : 0]!;
	const [cx, cy] = points[1]!;
	const [ex, ey] = points[target ? 0 : 2]!;
	const vx = 2 * (cx - x),
		vy = 2 * (cy - y);
	const ax = ex - x - vx,
		ay = ey - y - vy;
	const speed2 = vx * vx + vy * vy;
	// Keep both endpoint tangents in the same cone. Distance from the
	// origin then increases throughout the curve, so it cannot re-enter.
	const dot = vx * (ex - cx) + vy * (ey - cy);
	if (!(speed2 > 0 && dot > 0)) return null;
	return { x, y, vx, vy, ax, ay, speed: Math.sqrt(speed2), length: Math.hypot(ex - x, ey - y) };
}

export type Terminal = NonNullable<ReturnType<typeof prepareTerminal>>;

// Return the parameter at the disk boundary, or zero for the clipped fallback.
export function terminalExit(q: Terminal, radius: number, width: number): number {
	if (q.length <= radius + width || width > radius * 0.5) return 0;
	let t = radius / q.speed;
	const r2 = radius * radius;
	for (let i = 0; i < 4; i++) {
		if (!(t > 0 && t < 1)) return 0;
		const dx = t * (q.vx + t * q.ax),
			dy = t * (q.vy + t * q.ay);
		const error = dx * dx + dy * dy - r2;
		const tx = q.vx + 2 * t * q.ax,
			ty = q.vy + 2 * t * q.ay;
		if (Math.abs(error) <= r2 * 0.0001) {
			// A butt cap approximates the disk boundary only for near-radial exits.
			return Math.abs(dx * ty - dy * tx) <= 0.12 * (dx * tx + dy * ty) ? t : 0;
		}
		t -= error / (2 * (dx * tx + dy * ty));
	}
	return 0;
}

export function strokeTerminal(ctx: CanvasRenderingContext2D, q: Terminal, t: number) {
	// Exact de Casteljau prefix, with no extension past the halo centerline.
	ctx.beginPath();
	ctx.moveTo(q.x, q.y);
	ctx.quadraticCurveTo(
		q.x + (t * q.vx) / 2,
		q.y + (t * q.vy) / 2,
		q.x + t * (q.vx + t * q.ax),
		q.y + t * (q.vy + t * q.ay)
	);
	ctx.stroke();
}
