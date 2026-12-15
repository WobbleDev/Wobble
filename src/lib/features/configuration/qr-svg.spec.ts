import { describe, expect, it } from 'vitest';
import { encode } from 'uqr';
import { qrSvg } from './qr-svg.ts';

describe('qrSvg', () => {
	it('renders an SVG QR code whose module path matches uqr encode() for an invite ticket', () => {
		const ticket = 'wobble-invite://' + 'ab'.repeat(48);
		const svg = qrSvg(ticket, { label: 'Invite QR "code" <1> & more', border: 4, ecc: 'M' });
		const encoded = encode(ticket, { border: 4, ecc: 'M' });

		expect(svg).toContain(`viewBox="0 0 ${encoded.size} ${encoded.size}"`);
		expect(svg).toContain('role="img"');
		expect(svg).toContain('aria-label="Invite QR &quot;code&quot; &lt;1&gt; &amp; more"');

		const match = svg.match(/<path d="([^"]*)"/);
		expect(match).not.toBeNull();
		const commands = match![1];

		let expectedModules = 0;
		for (let y = 0; y < encoded.size; y += 1) {
			for (let x = 0; x < encoded.size; x += 1) {
				if (encoded.data[y]?.[x]) {
					expectedModules += 1;
					expect(commands).toContain(`M${x} ${y}h1v1h-1z`);
				}
			}
		}
		expect(commands.match(/M\d+ \d+h1v1h-1z/g)).toHaveLength(expectedModules);
	});

	it('rejects an empty payload', () => {
		expect(() => qrSvg('')).toThrow();
	});
});
