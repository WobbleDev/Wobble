import { afterEach, describe, expect, it, vi } from 'vitest';

const { isTauriTransport, listen } = vi.hoisted(() => ({
	isTauriTransport: vi.fn(() => false),
	listen: vi.fn()
}));

vi.mock('#lib/client/call.ts', async (original) => ({
	...(await original()),
	isTauriTransport
}));
vi.mock('@tauri-apps/api/event', () => ({ listen }));

import { listenForSync } from './sync-events.ts';

afterEach(() => {
	vi.clearAllMocks();
	isTauriTransport.mockReturnValue(false);
	vi.unstubAllGlobals();
});

describe('listenForSync', () => {
	it('receives browser CustomEvent updates and unsubscribes cleanly', async () => {
		const target = new EventTarget();
		vi.stubGlobal('window', target);
		const updated = vi.fn();
		const stop = await listenForSync(updated);

		target.dispatchEvent(
			new CustomEvent('wobble://sync-updated', { detail: { worksiteId: 'w1' } })
		);
		target.dispatchEvent(new CustomEvent('wobble://sync-updated', { detail: { wrong: true } }));
		expect(updated).toHaveBeenCalledTimes(1);
		expect(updated).toHaveBeenCalledWith('w1');

		stop();
		target.dispatchEvent(
			new CustomEvent('wobble://sync-updated', { detail: { worksiteId: 'w2' } })
		);
		expect(updated).toHaveBeenCalledTimes(1);
	});

	it('subscribes to native update and delivery events and cleans up both', async () => {
		isTauriTransport.mockReturnValue(true);
		const handlers = new Map<string, (event: { payload: unknown }) => void>();
		const stopUpdated = vi.fn();
		const stopDelivery = vi.fn();
		listen.mockImplementation(async (event: string, cb: (event: { payload: unknown }) => void) => {
			handlers.set(event, cb);
			return event === 'wobble://sync-updated' ? stopUpdated : stopDelivery;
		});

		const updated = vi.fn();
		const stop = await listenForSync(updated);

		handlers.get('wobble://sync-updated')?.({ payload: { worksiteId: 'w1' } });
		handlers.get('wobble://sync-delivery')?.({ payload: { worksiteId: 'w1' } });
		handlers.get('wobble://sync-delivery')?.({ payload: null });

		expect(updated).toHaveBeenNthCalledWith(1, 'w1');
		expect(updated).toHaveBeenNthCalledWith(2, 'w1', true);
		expect(updated).toHaveBeenCalledTimes(2);

		stop();
		expect(stopUpdated).toHaveBeenCalledTimes(1);
		expect(stopDelivery).toHaveBeenCalledTimes(1);
	});

	it('stops the first native listener if subscribing to delivery fails', async () => {
		isTauriTransport.mockReturnValue(true);
		const stopUpdated = vi.fn();
		listen.mockResolvedValueOnce(stopUpdated).mockRejectedValueOnce(new Error('listener failed'));

		await expect(listenForSync(vi.fn())).rejects.toThrow('listener failed');
		expect(stopUpdated).toHaveBeenCalledTimes(1);
	});
});
