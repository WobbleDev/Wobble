/**
 * Pure parser for the Mapping toolbar's zoom percentage input.
 *
 * Accepts whole numbers from 40 to 400 with optional surrounding whitespace and
 * at most one trailing `%` sign.
 */
export const MIN_ZOOM_PERCENT = 40;
export const MAX_ZOOM_PERCENT = 400;

export function parseZoomPercent(raw: string): number | undefined {
	const trimmed = raw.trim();
	const match = /^(\d+)(?:\s*%)?$/.exec(trimmed);
	if (!match) return undefined;
	const value = Number.parseInt(match[1], 10);
	if (!Number.isInteger(value) || value < MIN_ZOOM_PERCENT || value > MAX_ZOOM_PERCENT) {
		return undefined;
	}
	return value;
}
