import { test as base, type Browser } from '@playwright/test';
import { readFileSync } from 'node:fs';

const family = 'Public Sans';
const fontsource = new URL('../node_modules/@fontsource-variable/public-sans/', import.meta.url);

/** The Latin faces of the app's bundled font, as the package declares them. */
const faces = ['wght.css', 'wght-italic.css'].flatMap((sheet) =>
	[...readFileSync(new URL(sheet, fontsource), 'utf8').matchAll(/@font-face\s*{([^}]*)}/g)]
		.map(([, rule]) => ({
			file: /url\(\.\/(files\/public-sans-latin[^)]*)\)/.exec(rule)?.[1],
			style: /font-style:\s*([^;]+);/.exec(rule)?.[1] ?? 'normal',
			unicodeRange: /unicode-range:\s*([^;]+);/.exec(rule)?.[1] ?? 'U+0-10FFFF'
		}))
		.flatMap(({ file, ...face }) =>
			file ? [{ ...face, data: readFileSync(new URL(file, fontsource), 'base64') }] : []
		)
);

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
				// Built from bytes, so the font is there from the first paint, as a system font is: a
				// web font arriving late would change widths after the app has measured them.
				await context.addInitScript(
					({ family, faces }) => {
						for (const { data, style, unicodeRange } of faces) {
							const bytes = Uint8Array.from(atob(data), (char) => char.charCodeAt(0));
							const descriptors = { style, unicodeRange, weight: '100 900' };
							document.fonts.add(new FontFace(family, bytes, descriptors));
						}
						const sheet = new CSSStyleSheet();
						sheet.replaceSync(`:root { --font-sans-first: '${family}' }`);
						document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
					},
					{ family, faces }
				);
				return context;
			};
			await use(browser);
			browser.newContext = newContext;
		},
		{ scope: 'worker' }
	]
});
