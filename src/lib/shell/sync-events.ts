import { isRecord } from '#lib/client/api-decode.ts';
import { isTauriTransport } from '#lib/client/transport.ts';

/** One event for native commits and the offline browser fixture. */
export async function listenForSync(updated: (id: string, deliveryOnly?: boolean) => void) {
	const name = 'wobble://sync-updated';
	const receive = (data: unknown) => {
		if (isRecord(data) && typeof data.worksiteId === 'string') updated(data.worksiteId);
	};
	if (isTauriTransport()) {
		const { listen } = await import('@tauri-apps/api/event');
		const stop = await listen(name, (e) => receive(e.payload));
		try {
			const status = await listen('wobble://sync-delivery', ({ payload }) => {
				if (isRecord(payload) && typeof payload.worksiteId === 'string')
					updated(payload.worksiteId, true);
			});
			return () => {
				stop();
				status();
			};
		} catch (error) {
			stop();
			throw error;
		}
	}
	const handler = (event: Event) => {
		if (event instanceof CustomEvent) receive(event.detail);
	};
	window.addEventListener(name, handler);
	return () => window.removeEventListener(name, handler);
}
