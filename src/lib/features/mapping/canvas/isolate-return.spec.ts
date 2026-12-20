// @module-tag mapping
import { describe, expect, it } from 'vitest';
import { referenceFromCamera } from '../map-view-model.ts';
import { resolveIsolateReturn, type IsolateReturnSnapshot } from './isolate-return.ts';

function makeSnapshot(overrides: Partial<IsolateReturnSnapshot> = {}): IsolateReturnSnapshot {
	const layout = { width: 1000, height: 600 };
	const camera = { zoom: 1.75, panX: -120, panY: 45 };
	const framedZoom = 1;
	const live = { width: 1000, height: 600 };
	return {
		key: 'ws-1|free|1',
		camera,
		framedZoom,
		width: live.width,
		height: live.height,
		layout,
		reference: referenceFromCamera({ camera, layout, live }),
		referenceFramedZoom: referenceFromCamera({
			camera: { zoom: framedZoom, panX: 0, panY: 0 },
			layout,
			live
		}).zoom,
		...overrides
	};
}

describe('resolveIsolateReturn', () => {
	it('restores exact pan and zoom for the same key and viewport size', () => {
		const saved = makeSnapshot();
		const result = resolveIsolateReturn(saved, {
			key: 'ws-1|free|1',
			width: 1000,
			height: 600,
			layout: { width: 1000, height: 600 }
		});
		expect(result).toEqual({
			camera: saved.camera,
			framedZoom: 1,
			exact: true
		});
	});

	it('scales via cameraForSize after a resize with the same key', () => {
		const saved = makeSnapshot();
		const result = resolveIsolateReturn(saved, {
			key: 'ws-1|free|1',
			width: 800,
			height: 480,
			layout: { width: 1000, height: 600 }
		});
		expect(result).toBeDefined();
		expect(result!.exact).toBe(false);
		expect(result!.camera.zoom).toBeCloseTo(1.75 * 0.8);
	});

	it('returns undefined when the base key changed or reference is invalid', () => {
		const saved = makeSnapshot();
		expect(
			resolveIsolateReturn(saved, {
				key: 'ws-1|grouped|1',
				width: 1000,
				height: 600,
				layout: { width: 1000, height: 600 }
			})
		).toBeUndefined();

		expect(
			resolveIsolateReturn(makeSnapshot({ camera: { zoom: Number.NaN, panX: 0, panY: 0 } }), {
				key: 'ws-1|free|1',
				width: 1000,
				height: 600,
				layout: { width: 1000, height: 600 }
			})
		).toBeUndefined();
	});
});
