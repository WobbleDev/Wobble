import { expect, test as base } from '@playwright/test';
import type { Page } from '@playwright/test';
import { randomUUID } from 'node:crypto';
import {
	activateWorksite,
	activeWorksiteHeaderName,
	followActiveWorksite,
	shimDatabaseHeaderName
} from './api.ts';

/** Known credential for owned, disposable encrypted test databases only. */
export const TEST_PASSPHRASE = 'Wobble isolated fixture passphrase';

/** The `ui` suite's shim keeps its databases in memory, one for each test. */
const inMemory = process.env.WOBBLE_E2E_SUITE === 'ui';

/**
 * A fresh id for the running test. Random UUID so repeat-each and parallel workers never
 * collide (ids are primary keys across all Worksites).
 */
export function testId(prefix?: string): string {
	const id = randomUUID();
	return prefix ? `${prefix}-${id}` : id;
}

type TestWorksite = { id: string; name: string };

export const test = base.extend<{
	activeWorksite: TestWorksite;
	knownRoutes: void;
	splash: 'skip' | 'hold';
}>({
	// Specs that assert what the app looks like once it has settled after start-up keep the
	// hold, because the start-up screen covers that settling for users too.
	splash: ['skip', { option: true }],

	// The splash's minimum hold is ~1.5 s of every test.
	context: async ({ context, splash }, use) => {
		if (splash === 'skip') {
			await context.addInitScript(() => {
				window.wobbleSkipSplash = true;
			});
		}
		await use(context);
	},

	// `ui` suite: every request names this test's own database, which is dropped once its
	// browser context, a dependent of these headers, has closed.
	extraHTTPHeaders: async ({ extraHTTPHeaders, playwright, baseURL }, use) => {
		if (!inMemory) {
			await use(extraHTTPHeaders);
			return;
		}
		const headers = { ...extraHTTPHeaders, [shimDatabaseHeaderName]: randomUUID() };
		await use(headers);
		const shim = await playwright.request.newContext({ baseURL, extraHTTPHeaders: headers });
		const dropped = await shim.delete('/api/shim/database');
		expect(dropped.ok(), await dropped.text()).toBeTruthy();
		await shim.dispose();
	},

	// Every API call a spec makes names the Active Worksite, so the suite no longer
	// depends on a cookie the server set.
	request: async ({ playwright, baseURL, extraHTTPHeaders }, use) => {
		const bootstrap = await playwright.request.newContext({ baseURL, extraHTTPHeaders });
		const boot = await bootstrap.get('/api/boot-status');
		expect(boot.ok()).toBeTruthy();
		const status = await boot.json();
		if (status.state === 'open') expect(status.encrypted).toBe(true);
		if (status.state !== 'open') {
			expect(status.state).toBe('locked');
			expect(status.legacyPlaintext).toBe(false);
			expect(status.markerPending).toBe(false);
			const unlocked = await bootstrap.post(
				status.firstRun ? '/api/boot-create' : '/api/boot-unlock',
				{
					data: {
						passphrase: TEST_PASSPHRASE,
						...(status.firstRun ? { confirm: TEST_PASSPHRASE } : {})
					}
				}
			);
			if (unlocked.status() === 409) {
				// Another worker created or unlocked the store first: it must be open now.
				const after = await (await bootstrap.get('/api/boot-status')).json();
				expect(after.state).toBe('open');
				expect(after.encrypted).toBe(true);
			} else {
				expect(unlocked.status()).toBe(200);
				expect((await unlocked.json()).encrypted).toBe(true);
			}
		}
		const created = await bootstrap.post('/api/worksite');
		expect(created.status()).toBe(201);
		const { worksite } = (await created.json()) as { worksite: TestWorksite };
		await bootstrap.dispose();

		const request = await playwright.request.newContext({
			baseURL,
			extraHTTPHeaders: { ...extraHTTPHeaders, [activeWorksiteHeaderName]: worksite.id }
		});
		await use(request);
		await request.dispose();
	},

	activeWorksite: [
		async ({ context, request, extraHTTPHeaders }, use) => {
			const selected = await request.get('/api/worksite');
			const { worksite } = (await selected.json()) as { worksite: TestWorksite };
			await activateWorksite(context, worksite.id, extraHTTPHeaders);
			await followActiveWorksite(context, extraHTTPHeaders);
			await use(worksite);
		},
		{ auto: true }
	],

	// The core answers 501 to a request it has no route for. The screen may hide that, so the
	// test fails here.
	knownRoutes: [
		async ({ context }, use) => {
			const unknown = new Set<string>();
			context.on('response', (response) => {
				if (response.status() !== 501) return;
				unknown.add(`${response.request().method()} ${new URL(response.url()).pathname}`);
			});
			await use();
			expect([...unknown], 'Requests the core has no route for').toEqual([]);
		},
		{ auto: true }
	]
});

/**
 * How many elements under main the user could scroll (auto/scroll overflow with
 * excess). A [data-scroll-region] is a panel's own inner scroller, the one
 * deliberate kind, so it is not counted: the surface itself must not scroll.
 */
export async function scrollableOverflow(page: Page): Promise<number> {
	return page.evaluate(() => {
		const main = document.querySelector('main');
		if (!main) return 0;
		let count = 0;
		for (const el of main.querySelectorAll('*')) {
			if (el.matches('[data-scroll-region]')) continue;
			const style = getComputedStyle(el);
			if (/(auto|scroll)/.test(style.overflowY) && el.scrollHeight > el.clientHeight + 1) {
				count += 1;
			}
			if (/(auto|scroll)/.test(style.overflowX) && el.scrollWidth > el.clientWidth + 1) {
				count += 1;
			}
		}
		return count;
	});
}

/**
 * Content that is hidden rather than shown: an element clipping overflow it
 * cannot fit. A no-scroll surface fits by scrolling a panel inside itself or
 * compacting, so this must stay empty there. Three kinds of clipping are
 * deliberate and skipped: the scroll region, whose clipping is the mechanism; the bullseye chart backdrop, which is
 * oversized on purpose and dragged to; and screen-reader-only text, whose whole
 * job is to leave the visual flow.
 */
export async function clippedContent(page: Page): Promise<string[]> {
	return page.evaluate(() => {
		const main = document.querySelector('main');
		if (!main) return [];
		const found: string[] = [];
		for (const el of main.querySelectorAll('*')) {
			if (el.closest('[data-scroll-region], [data-bullseye-base], .sr-only')) continue;
			const style = getComputedStyle(el);
			if (!/(hidden|clip)/.test(style.overflowY)) continue;
			if (el.scrollHeight <= el.clientHeight + 1) continue;
			const slot = el.getAttribute('data-slot') ?? '';
			const cls = typeof el.className === 'string' ? el.className.slice(0, 40) : '';
			found.push(
				`${el.tagName.toLowerCase()}[${slot}${cls}] ${el.clientHeight}/${el.scrollHeight}`
			);
		}
		return found;
	});
}

export { expect };
