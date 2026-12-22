/** The sizes the layout and the drawing must agree on. */

/** Map units a frame leaves past the widest dot, for the names beside the dots. */
export const labelGap = 8;

/** Screen pixels the camera leaves clear inside the free canvas when it frames the map. */
export const framingPadding = 28;

/** The room a group heading takes, where its text has not been measured. */
export const headingHeight = 15;

/**
 * A Worker's dot radius from its recorded Relationship count and base scoped
 * scene population (before highlighting or Isolate).
 *
 * For `d = clamp(degree, 0, 5)` and `t = clamp((n - 12) / 20, 0, 1)`, the
 * approved formula is `4 + 4d - 6(1 - t)(d / 5)²`:
 * - At `n <= 12`: `4, 7.76, 11.04, 13.84, 16.16, 18`.
 * - At `n >= 32` (or when `baseWorkerCount` is omitted): `4, 8, 12, 16, 20, 24`.
 *
 * The cap means a radius never reports an exact count back — the count stays
 * in the node's accessible name and in the dossier, which is where exactness
 * lives.
 */
export function nodeRadius(relationshipCount: number, baseWorkerCount?: number): number {
	const raw = Number.isFinite(relationshipCount) ? Math.floor(relationshipCount) : 0;
	const degree = Math.min(5, Math.max(0, raw));
	const t =
		baseWorkerCount === undefined || !Number.isFinite(baseWorkerCount)
			? 1
			: Math.min(1, Math.max(0, (baseWorkerCount - 12) / 20));
	const d = degree / 5;
	return 4 + 4 * degree - 6 * (1 - t) * d * d;
}
