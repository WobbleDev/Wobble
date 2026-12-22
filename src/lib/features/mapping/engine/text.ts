/**
 * Text sizes as plain numbers: the snapshot the layout reads, the conservative estimate
 * that fills it without a page, and the revision that says when it changed.
 */
import { estimateLabelWidth } from '../labels/graph-label-placement.ts';
import { headingHeight } from './geometry.ts';

export type TextSize = { width: number; height: number; baseline?: number };

export type TextSnapshot = {
	source: 'measured' | 'estimate';
	/** Changes exactly when a displayed string or its effective font metrics change. */
	revision: string;
	/** Worker id to the size of its displayed name, in CSS pixels. */
	names: ReadonlyMap<string, TextSize>;
	/** Region key to the size of its heading, count included, in CSS pixels. */
	headings: ReadonlyMap<string, TextSize>;
};

export type NameText = { id: string; text: string };
export type HeadingText = { key: string; label: string; count: number; child: boolean };

/** The screen sizes the map draws its text at, before any zoom. */
export const nameFontPx = 12;
export const headingFontPx = 11;
/** The estimate leaves room for the proportional face and the stroke that keeps text legible. */
const nameHeightPx = 14;

function hashOf(parts: readonly string[]): string {
	let hash = 2166136261;
	for (const part of parts) {
		for (let i = 0; i < part.length; i += 1) {
			hash ^= part.charCodeAt(i);
			hash = Math.imul(hash, 16777619);
		}
		hash ^= 0x1f;
	}
	return (hash >>> 0).toString(36);
}

/** Changes exactly when a string, its size or the fonts that drew it change. */
export function revisionOf(
	source: string,
	fonts: string,
	names: ReadonlyMap<string, TextSize>,
	headings: ReadonlyMap<string, TextSize>,
	texts: readonly string[]
): string {
	const round = (value: number) => String(Math.round(value * 100) / 100);
	return `${source}:${hashOf([
		fonts,
		...texts,
		...[...names].map(
			([id, size]) =>
				`${id}=${round(size.width)}x${round(size.height)}@${round(size.baseline ?? 0)}`
		),
		...[...headings].map(
			([key, size]) =>
				`${key}=${round(size.width)}x${round(size.height)}@${round(size.baseline ?? 0)}`
		)
	])}`;
}

export function estimateTextSnapshot(
	names: readonly NameText[],
	headings: readonly HeadingText[]
): TextSnapshot {
	const nameSizes = new Map<string, TextSize>(
		names.map(({ id, text }) => [
			id,
			{
				width: estimateLabelWidth(text, nameFontPx) + text.length * nameFontPx * 0.12 + 3,
				height: nameHeightPx
			}
		])
	);
	const headingSizes = new Map<string, TextSize>(
		headings.map(({ key, label, count }) => [
			key,
			{
				width: [...`${label}  · ${count}`].length * headingFontPx * 0.72,
				height: headingHeight
			}
		])
	);
	return {
		source: 'estimate',
		revision: revisionOf('estimate', '', nameSizes, headingSizes, [
			...names.map((n) => n.text),
			...headings.map((h) => h.label)
		]),
		names: nameSizes,
		headings: headingSizes
	};
}
