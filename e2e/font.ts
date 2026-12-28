import { test as base, type Browser } from '@playwright/test';

/**
 * The app leads with the system's fonts, so layout would differ from one machine to the next.
 * Every browser context a test opens draws the sans text in the bundled Public Sans instead.
 * Specs take `test` from here or from `fixtures.ts`; lint refuses `@playwright/test`'s own.
 */
export const test = base.extend<object, { browser: Browser }>({
	browser: [
		async ({ browser }, use) => {
			const newContext = browser.newContext.bind(browser);
			// The built-in `context` and `page` fixtures and `browser.newPage()` all come here.
			browser.newContext = async (options) => {
				const context = await newContext(options);
				await context.addInitScript(() => {
					const sheet = new CSSStyleSheet();
					sheet.replaceSync(":root { --font-sans-first: 'Public Sans Variable' }");
					document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
				});
				return context;
			};
			await use(browser);
			browser.newContext = newContext;
		},
		{ scope: 'worker' }
	]
});
