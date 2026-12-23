// @module-tag mapping
import { tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { createToolbarZoom, type ToolbarZoomHost } from './toolbar-zoom.svelte.ts';

function setup() {
	const panZoom = {
		zoom: 2.5,
		framedZoom: 2,
		panX: 0,
		panY: 0,
		animating: false,
		revision: 1,
		zoomToPercent: vi.fn()
	};
	const input = { focus: vi.fn(), select: vi.fn() };
	const host = {
		panZoom: () => panZoom,
		hasScene: () => true,
		onResetFrame: vi.fn(),
		input: () => input,
		setTimer: vi.fn<ToolbarZoomHost['setTimer']>(() => 1),
		clearTimer: vi.fn()
	};
	return { zoom: createToolbarZoom(host), panZoom, input, host };
}

describe('toolbar zoom entry', () => {
	it('selects the framed percentage after opening and applies a valid draft', async () => {
		const { zoom, panZoom, input } = setup();
		zoom.openZoomPopover(true);
		expect(zoom.draft).toBe('125');
		expect(input.focus).not.toHaveBeenCalled();
		await tick();
		expect(input.focus).toHaveBeenCalledOnce();
		expect(input.select).toHaveBeenCalledOnce();

		zoom.draft = ' 175% ';
		zoom.applyZoomDraft();
		expect(panZoom.zoomToPercent).toHaveBeenCalledWith(175);
		expect(zoom.open).toBe(false);
		expect(zoom.error).toBe(false);
	});

	it('keeps an invalid draft open and focused until the next edit clears the error', async () => {
		const { zoom, panZoom, input } = setup();
		zoom.openZoomPopover(true);
		await tick();
		zoom.draft = '401';
		zoom.applyZoomDraft();
		expect(zoom.open).toBe(true);
		expect(zoom.error).toBe(true);
		expect(input.focus).toHaveBeenCalledTimes(2);
		expect(panZoom.zoomToPercent).not.toHaveBeenCalled();
		zoom.clearError();
		expect(zoom.error).toBe(false);
	});

	it('discards a cancelled draft when the popover reopens', () => {
		const { zoom, panZoom } = setup();
		zoom.openZoomPopover(true);
		zoom.draft = '200';
		zoom.close();
		expect(zoom.open).toBe(false);
		zoom.openZoomPopover(true);
		expect(zoom.draft).toBe('125');
		expect(panZoom.zoomToPercent).not.toHaveBeenCalled();
	});
});

describe('toolbar Fit confirmation', () => {
	it('waits for the reset animation to land, then confirms for 1200 ms', () => {
		const { zoom, panZoom, host } = setup();
		host.onResetFrame.mockImplementation(() => {
			panZoom.animating = true;
			panZoom.revision++;
		});
		zoom.triggerFit();
		zoom.followFit();
		expect(host.onResetFrame).toHaveBeenCalledOnce();
		expect(zoom.fitConfirmed).toBe(false);
		expect(host.setTimer).not.toHaveBeenCalled();

		panZoom.animating = false;
		zoom.followFit();
		expect(zoom.fitConfirmed).toBe(true);
		expect(host.setTimer).toHaveBeenCalledWith(expect.any(Function), 1200);
		const [expire] = host.setTimer.mock.calls[0];
		expire();
		expect(zoom.fitConfirmed).toBe(false);
	});

	it('never confirms an animation superseded by another camera command', () => {
		const { zoom, panZoom, host } = setup();
		panZoom.animating = true;
		zoom.triggerFit();
		panZoom.revision++;
		panZoom.animating = false;
		zoom.followFit();
		expect(zoom.fitConfirmed).toBe(false);
		expect(host.setTimer).not.toHaveBeenCalled();
	});

	it.each(['zoom', 'panX', 'panY'] as const)('ends confirmation early when %s changes', (key) => {
		const { zoom, panZoom, host } = setup();
		zoom.triggerFit();
		zoom.followFit();
		expect(zoom.fitConfirmed).toBe(true);
		panZoom[key]++;
		zoom.followFit();
		expect(zoom.fitConfirmed).toBe(false);
		expect(host.clearTimer).toHaveBeenCalledWith(1);
	});

	it('ignores Fit without a scene', () => {
		const { zoom, host } = setup();
		host.hasScene = () => false;
		zoom.triggerFit();
		expect(host.onResetFrame).not.toHaveBeenCalled();
		expect(zoom.fitConfirmed).toBe(false);
	});
});
