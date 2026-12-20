// @module-tag mapping
import { describe, expect, it } from 'vitest';
import { computeDossierPanOffset } from './dossier-pan.ts';

const canvas = { left: 0, top: 0, right: 1000, bottom: 700 };

describe('computeDossierPanOffset', () => {
	it('returns zero movement when target is already clear', () => {
		const offset = computeDossierPanOffset({
			target: { left: 400, top: 300, right: 520, bottom: 340 },
			canvas,
			obstacles: [{ left: 680, top: 60, right: 988, bottom: 600 }]
		});
		expect(offset).toEqual({ dx: 0, dy: 0 });
	});

	it('nudges left to clear a docked right-side dossier with 12 px clearance', () => {
		const offset = computeDossierPanOffset({
			target: { left: 640, top: 300, right: 740, bottom: 340 },
			canvas,
			obstacles: [{ left: 680, top: 60, right: 988, bottom: 600 }]
		});
		// Must align right edge to 680 - 12 = 668 -> dx = -72
		expect(offset).toEqual({ dx: -72, dy: 0 });
	});

	it('breaks equal-distance ties by least vertical movement first', () => {
		const offset = computeDossierPanOffset({
			target: { left: 956, top: 656, right: 996, bottom: 696 },
			canvas: { left: 0, top: 0, right: 1000, bottom: 700 },
			obstacles: []
		});
		expect(offset).toEqual({ dx: -8, dy: -8 });
		// Test pure horizontal vs vertical tie:
		const tie = computeDossierPanOffset({
			target: { left: 450, top: 450, right: 550, bottom: 550 },
			canvas: { left: 0, top: 0, right: 1000, bottom: 1000 },
			obstacles: [{ left: 400, top: 400, right: 600, bottom: 600 }],
			clearance: 0
		});
		// dx = -150 or +150 (dy=0) beats dy = -150 or +150 (dx=0)
		expect(tie).toEqual({ dx: -150, dy: 0 });
	});

	it('falls back to dot-only when the full label cannot fit', () => {
		const offset = computeDossierPanOffset({
			target: { left: 0, top: 200, right: 1200, bottom: 240 },
			dot: { left: 200, top: 210, right: 220, bottom: 230 },
			canvas: { left: 0, top: 0, right: 500, bottom: 400 },
			obstacles: [{ left: 250, top: 0, right: 500, bottom: 400 }]
		});
		expect(offset).toEqual({ dx: 0, dy: 0 });
	});
});
