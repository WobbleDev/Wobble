import { describe, expect, it, vi } from 'vitest';
import { holdWindowClose } from './unsaved-guards.svelte.ts';
import { UnsavedChanges } from '#lib/shared/app/unsaved-changes.svelte.ts';

const desktop = vi.hoisted(() => ({
	requestClose: undefined as ((keepOpen: () => void) => void) | undefined,
	destroyWindow: vi.fn(async () => {})
}));

vi.mock('#lib/client/tauri-window.ts', () => ({
	destroyWindow: desktop.destroyWindow,
	exitApp: vi.fn(),
	onQuitRequested: vi.fn(),
	onWindowCloseRequested: (onRequest: (keepOpen: () => void) => void) => {
		desktop.requestClose = onRequest;
		return () => {};
	}
}));

describe('closing the window with unsaved changes', () => {
	it('holds the window, asks, and closes only on Discard', async () => {
		const unsaved = new UnsavedChanges(() => true);
		const keepOpen = vi.fn();
		holdWindowClose(unsaved);

		desktop.requestClose!(keepOpen);

		expect(keepOpen).toHaveBeenCalledOnce();
		expect(unsaved.open).toBe(true);
		expect(desktop.destroyWindow).not.toHaveBeenCalled();

		unsaved.stay();
		expect(desktop.destroyWindow).not.toHaveBeenCalled();

		desktop.requestClose!(keepOpen);
		await unsaved.discard();
		expect(desktop.destroyWindow).toHaveBeenCalledOnce();
	});
});
