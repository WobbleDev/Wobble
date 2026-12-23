import type { BrowserContext, Page } from '@playwright/test';
import { activeWorksiteHeaderName } from './api.ts';
import type { MockBackend } from './mock-api.ts';

/**
 * Wires Playwright API route interception to the in-memory mock backend and records misses.
 * A miss is answered with 599 here, so it never reaches the server's `/api` proxy.
 */
export async function installMockRoutes(
	target: Page | BrowserContext,
	backend: MockBackend,
	misses: Set<string>,
	onMiss?: (request: string) => void
): Promise<void> {
	// What Vite's `/api` proxy would forward, and no module path that merely contains `api/`.
	await target.route(
		(url) => url.pathname.startsWith('/api'),
		async (route) => {
			const req = route.request();
			const url = new URL(req.url());
			let body: unknown;
			try {
				body = req.postDataJSON();
			} catch {
				body = undefined;
			}
			const res = backend.handle(
				req.method(),
				url.pathname + url.search,
				body,
				req.headers()[activeWorksiteHeaderName]
			);
			if (res.status === 599) {
				const miss = `${req.method()} ${url.pathname}${url.search}`;
				misses.add(miss);
				onMiss?.(miss);
			}
			await route.fulfill({
				status: res.status,
				contentType: 'application/json',
				headers: res.headers,
				body: JSON.stringify(res.body)
			});
		}
	);
}
