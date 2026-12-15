import { encode } from 'uqr';

export type QrSvgOptions = {
	/** Preferred accessible label for the rendered image. */
	label?: string;
	/** Quiet-zone modules on every side. Defaults to 4. */
	border?: number;
	/** Error-correction level. Defaults to M. */
	ecc?: 'L' | 'M' | 'Q' | 'H';
};

/**
 * Renders `text` as a standalone, scannable SVG QR code. The QR modules come from the
 * zero-dependency `uqr` package; the SVG path is generated here as a pure string helper.
 */
export function qrSvg(text: string, options: QrSvgOptions = {}): string {
	if (!text) {
		throw new Error('QR code payload must not be empty.');
	}
	const { size, data } = encode(text, {
		ecc: options.ecc ?? 'M',
		border: options.border ?? 4
	});
	let path = '';
	for (let y = 0; y < size; y += 1) {
		const row = data[y] ?? [];
		for (let x = 0; x < size; x += 1) {
			if (!row[x]) continue;
			path += `M${x} ${y}h1v1h-1z`;
		}
	}
	const label = (options.label ?? 'QR code').replace(/[<>&"]/g, (ch) =>
		ch === '<' ? '&lt;' : ch === '>' ? '&gt;' : ch === '&' ? '&amp;' : '&quot;'
	);
	return (
		`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${size} ${size}" ` +
		`width="${size}" height="${size}" role="img" aria-label="${label}" ` +
		`shape-rendering="crispEdges">` +
		`<rect width="${size}" height="${size}" fill="#fff"/>` +
		`<path d="${path}" fill="#000"/></svg>`
	);
}
