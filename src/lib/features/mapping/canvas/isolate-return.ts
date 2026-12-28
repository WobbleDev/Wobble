import { cameraForSize } from '../map-view-model.ts';

export type Camera = { zoom: number; panX: number; panY: number };

export type IsolateReturnSnapshot = {
	/** Base scene key: Worksite, base scope, grouping, view and base layout revision (excluding Isolate). */
	key: string;
	camera: Camera;
	framedZoom: number;
	width: number;
	height: number;
	layout: { width: number; height: number };
	reference: Camera;
	referenceFramedZoom: number;
};

export type IsolateReturnResolution = {
	camera: Camera;
	framedZoom: number;
	exact: boolean;
};

function isValidCamera(camera: Camera): boolean {
	return (
		Number.isFinite(camera.zoom) &&
		camera.zoom > 0 &&
		Number.isFinite(camera.panX) &&
		Number.isFinite(camera.panY)
	);
}

/**
 * Resolves the camera to restore when exiting Isolate.
 *
 * - Same key and unchanged viewport dimensions: restores exact pan and zoom (including manual crops).
 * - Same key after resize: scales via `cameraForSize` to preserve center and relative zoom.
 * - Different key or invalid reference: returns `undefined` so the caller uses a valid full fit.
 */
export function resolveIsolateReturn(
	saved: IsolateReturnSnapshot | undefined,
	current: {
		key: string;
		width: number;
		height: number;
		layout: { width: number; height: number };
	}
): IsolateReturnResolution | undefined {
	if (!saved) return undefined;
	if (saved.key !== current.key) return undefined;
	if (
		!isValidCamera(saved.camera) ||
		!isValidCamera(saved.reference) ||
		!Number.isFinite(saved.framedZoom) ||
		saved.framedZoom <= 0 ||
		!Number.isFinite(saved.referenceFramedZoom) ||
		saved.referenceFramedZoom <= 0 ||
		current.width <= 0 ||
		current.height <= 0
	) {
		return undefined;
	}

	if (saved.width === current.width && saved.height === current.height) {
		return {
			camera: { ...saved.camera },
			framedZoom: saved.framedZoom,
			exact: true
		};
	}

	const live = { width: current.width, height: current.height };
	const camera = cameraForSize({ reference: saved.reference, layout: saved.layout, live });
	const framedZoom = cameraForSize({
		reference: { zoom: saved.referenceFramedZoom, panX: 0, panY: 0 },
		layout: saved.layout,
		live
	}).zoom;

	if (!isValidCamera(camera) || !Number.isFinite(framedZoom) || framedZoom <= 0) {
		return undefined;
	}

	return {
		camera,
		framedZoom,
		exact: false
	};
}
