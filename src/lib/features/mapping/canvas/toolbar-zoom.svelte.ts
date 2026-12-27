/** Zoom entry and the brief confirmation once Fit reaches its destination. */
import { tick } from 'svelte';
import { parseZoomPercent } from '../zoom-input.ts';

export type ToolbarZoomCamera = {
	zoom: number;
	framedZoom: number;
	panX: number;
	panY: number;
	animating: boolean;
	revision: number;
	zoomToPercent: (percent: number) => void;
};

export type ToolbarZoomHost = {
	panZoom: () => ToolbarZoomCamera;
	hasScene: () => boolean;
	onResetFrame: () => void;
	input: () => Pick<HTMLInputElement, 'focus' | 'select'> | null;
	setTimer: (callback: () => void, delay: number) => number;
	clearTimer: (timer: number) => void;
};

export function createToolbarZoom(host: ToolbarZoomHost) {
	let zoomOpen = $state(false);
	const zoomPercent = $derived.by(() => {
		const panZoom = host.panZoom();
		return Math.round((panZoom.zoom / panZoom.framedZoom) * 100);
	});
	let zoomDraft = $state('');
	let zoomError = $state(false);

	function openZoomPopover(nextOpen: boolean) {
		zoomOpen = nextOpen;
		if (nextOpen) {
			zoomDraft = String(zoomPercent);
			zoomError = false;
			void tick().then(() => {
				host.input()?.focus();
				host.input()?.select();
			});
		} else {
			zoomError = false;
		}
	}

	function applyZoomDraft() {
		const parsed = parseZoomPercent(zoomDraft);
		if (parsed === undefined) {
			zoomError = true;
			host.input()?.focus();
			return;
		}
		zoomError = false;
		host.panZoom().zoomToPercent(parsed);
		zoomOpen = false;
	}

	let fitConfirmed = $state(false);
	let fitPendingRevision = $state<number | undefined>(undefined);
	let fitConfirmTimer: number | undefined;
	let fitSnapshot: { zoom: number; panX: number; panY: number } | undefined;

	function cancelFitConfirmation() {
		if (fitConfirmTimer !== undefined) {
			host.clearTimer(fitConfirmTimer);
			fitConfirmTimer = undefined;
		}
		fitConfirmed = false;
		fitPendingRevision = undefined;
		fitSnapshot = undefined;
	}

	function confirmFit() {
		cancelFitConfirmation();
		fitConfirmed = true;
		const panZoom = host.panZoom();
		fitSnapshot = { zoom: panZoom.zoom, panX: panZoom.panX, panY: panZoom.panY };
		fitConfirmTimer = host.setTimer(() => {
			fitConfirmed = false;
			fitConfirmTimer = undefined;
			fitSnapshot = undefined;
		}, 1200);
	}

	function triggerFit() {
		if (!host.hasScene()) return;
		cancelFitConfirmation();
		host.onResetFrame();
		const panZoom = host.panZoom();
		if (panZoom.animating) {
			fitPendingRevision = panZoom.revision;
		} else {
			confirmFit();
		}
	}

	/** Follow the same Fit animation until it lands or another command takes over. */
	function followFit() {
		const panZoom = host.panZoom();
		const animating = panZoom.animating;
		const revision = panZoom.revision;
		const zoom = panZoom.zoom;
		const panX = panZoom.panX;
		const panY = panZoom.panY;
		if (fitPendingRevision !== undefined) {
			if (revision !== fitPendingRevision) {
				cancelFitConfirmation();
			} else if (!animating) {
				confirmFit();
			}
		} else if (
			fitConfirmed &&
			fitSnapshot &&
			(zoom !== fitSnapshot.zoom || panX !== fitSnapshot.panX || panY !== fitSnapshot.panY)
		) {
			cancelFitConfirmation();
		}
	}

	return {
		get open() {
			return zoomOpen;
		},
		get percent() {
			return zoomPercent;
		},
		get draft() {
			return zoomDraft;
		},
		set draft(value: string) {
			zoomDraft = value;
		},
		get error() {
			return zoomError;
		},
		get fitConfirmed() {
			return fitConfirmed;
		},
		clearError() {
			if (zoomError) zoomError = false;
		},
		close() {
			zoomOpen = false;
		},
		openZoomPopover,
		applyZoomDraft,
		triggerFit,
		followFit,
		cancelFitConfirmation
	};
}
