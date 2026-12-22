// `npm run preview:scenario -- <name> [--check]`: opens one prepared screen from
// e2e/scenarios/ on Vite with hot reload, every `/api` request answered by the browser
// mock (no Rust core, no database). Enter resets the data and reloads the screen.
// `--check` does it without a window: open, reset once, time a stylesheet edit, exit 0 or 1.
// `--density`, `--language`, `--theme` and `--reduced-motion` save that app setting with the
// scenario's data; `--viewport 1024x640` sizes the page.
// Needs a Node that strips TypeScript types (22.18+ or 24), like verify.mjs.
import {
	mkdtempSync,
	readdirSync,
	readFileSync,
	realpathSync,
	rmSync,
	writeFileSync
} from 'node:fs';
import { createServer as createPortProbe, type AddressInfo } from 'node:net';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { parseArgs } from 'node:util';
import { chromium, type Page } from '@playwright/test';
import { createServer, type Plugin } from 'vite';
import { activateWorksite } from '../e2e/api.ts';
import { createMockBackend, createMockRequest, type MockBackend } from '../e2e/mock-api.ts';
import { installMockRoutes } from '../e2e/mock-routes.ts';
import type { Scenario } from '../e2e/scenarios/workers-filtered.ts';
import {
	densityPreferences,
	languagePreferences,
	reduceMotionPreferences,
	themePreferences,
	type AppSettings
} from '../src/lib/shared/app/app-settings.ts';

const root = fileURLToPath(new URL('..', import.meta.url));
const scenarioDir = new URL('../e2e/scenarios/', import.meta.url);
const stylesheet = fileURLToPath(new URL('../src/routes/layout.css', import.meta.url));

/** What any scenario can be opened with. Anything left out keeps the app's default. */
export type ScreenOptions = {
	density?: AppSettings['density'];
	language?: AppSettings['language'];
	theme?: AppSettings['theme'];
	reducedMotion?: AppSettings['reduceMotion'];
	viewport?: { width: number; height: number };
};

/** The flags that save an app setting, and the values the app accepts for each. */
const settingFlags = [
	{ flag: 'density', option: 'density', setting: 'density', allowed: densityPreferences },
	{ flag: 'language', option: 'language', setting: 'language', allowed: languagePreferences },
	{ flag: 'theme', option: 'theme', setting: 'theme', allowed: themePreferences },
	{
		flag: 'reduced-motion',
		option: 'reducedMotion',
		setting: 'reduceMotion',
		allowed: reduceMotionPreferences
	}
] as const;

/** The flags' text as options. Throws, naming what is allowed, on a value that is not. */
function screenOptions(values: Record<string, unknown>): ScreenOptions {
	const options: Record<string, unknown> = {};
	for (const { flag, option, allowed } of settingFlags) {
		const value = values[flag];
		if (value === undefined) continue;
		if (!(allowed as readonly unknown[]).includes(value)) {
			throw new Error(`--${flag} must be one of: ${allowed.join(', ')}.`);
		}
		options[option] = value;
	}
	const { viewport } = values;
	if (viewport !== undefined) {
		const size = /^([1-9]\d{2,3})x([1-9]\d{2,3})$/.exec(String(viewport));
		if (!size) {
			throw new Error('--viewport must be WIDTHxHEIGHT, each from 100 to 9999, such as 1024x640.');
		}
		options.viewport = { width: Number(size[1]), height: Number(size[2]) };
	}
	return options;
}

/** A backend holding the scenario's data. Ids count up, so every build is identical. */
async function seededBackend(scenario: Scenario, options: ScreenOptions): Promise<MockBackend> {
	let count = 0;
	const backend = createMockBackend(() => `preview-${++count}`);
	const request = createMockRequest(backend);
	await scenario.build(request);
	// One setting per write, as the core accepts them.
	for (const { option, setting } of settingFlags) {
		if (options[option] === undefined) continue;
		const saved = await request.put('/api/settings', { data: { [setting]: options[option] } });
		if (!saved.ok()) throw new Error(`Could not save ${setting}: ${await saved.text()}`);
	}
	return backend;
}

const freePort = () =>
	new Promise<number>((resolve) => {
		const probe = createPortProbe();
		probe.listen(0, '127.0.0.1', () => {
			const { port } = probe.address() as AddressInfo;
			probe.close(() => resolve(port));
		});
	});

/**
 * A CSS file outside the repository that Vite serves as the end of the app's root stylesheet,
 * so `--check` can time a real file change without writing to the source tree.
 */
function stylesheetProbe() {
	// The real path: macOS reports changes under /private/var, not the /var link.
	const directory = realpathSync(mkdtempSync(join(tmpdir(), 'wobble-preview-')));
	const file = join(directory, 'probe.css');
	writeFileSync(file, '');
	const remove = () => rmSync(directory, { recursive: true, force: true });
	// Ctrl+C ends the process without `close()`.
	process.once('exit', remove);
	const plugin: Plugin = {
		name: 'preview-stylesheet-probe',
		enforce: 'pre',
		transform(code, id) {
			if (id.split('?')[0] !== stylesheet) return;
			this.addWatchFile(file);
			return code + readFileSync(file, 'utf8');
		}
	};
	return {
		file,
		plugin,
		remove() {
			process.off('exit', remove);
			remove();
		}
	};
}

/** Starts Vite and Chromium with the mock in front of `/api`. `open()` shows the screen. */
export async function openScenario(
	scenario: Scenario,
	{ headless, ...options }: ScreenOptions & { headless: boolean }
) {
	let backend = await seededBackend(scenario, options);
	const port = await freePort();
	const probe = stylesheetProbe();
	const server = await createServer({
		root,
		configFile: `${root}vite.config.ts`,
		plugins: [probe.plugin],
		server: {
			host: '127.0.0.1',
			port,
			strictPort: true,
			// Only the window has the mock. A request from anywhere else, such as this server's
			// link opened in another browser, gets a 404 and never reaches a running core.
			proxy: {
				'/api': {
					target: `http://127.0.0.1:${process.env.WOBBLE_SHIM_PORT ?? 4173}`,
					bypass: () => false
				}
			}
		}
	});
	await server.listen();
	const url = `http://127.0.0.1:${port}`;
	const browser = await chromium.launch({ headless }).catch(async (error) => {
		await server.close();
		throw error;
	});
	const context = await browser.newContext({
		baseURL: url,
		// A window a person can resize; a fixed desktop size without one.
		viewport: options.viewport ?? (headless ? { width: 1440, height: 900 } : null)
	});
	await context.addInitScript(() => {
		window.wobbleSkipSplash = true;
	});
	await activateWorksite(context, backend.worksite.id);
	const misses = new Set<string>();
	await installMockRoutes(
		context,
		{
			worksite: backend.worksite,
			handle: (...args) => backend.handle(...args)
		},
		misses,
		(miss) => console.error(`599 ${miss}: the mock does not know this request`)
	);
	const page = await context.newPage();
	// Unsaved work must not stop a reset. Other dialogs are dismissed, as Playwright does itself.
	page.on('dialog', (dialog) =>
		dialog.type() === 'beforeunload' ? dialog.accept() : dialog.dismiss()
	);

	const open = async (timeout?: number) => {
		await page.goto(scenario.path, { timeout: 60_000 });
		await scenario.shows(page, timeout);
	};
	return {
		url,
		page,
		probe: probe.file,
		misses,
		open,
		/** A copy of everything the mock holds. */
		dataset: () => backend.handle('GET', '/api/dataset').body,
		async reset() {
			// Leave the screen first, so a save still on its way cannot land in the fresh data.
			await page.goto('about:blank');
			backend = await seededBackend(scenario, options);
			await open();
		},
		async close() {
			await browser.close();
			await server.close();
			probe.remove();
		}
	};
}

/**
 * Writes a rule into the stylesheet probe and waits for the open page to apply it without
 * reloading. Returns the milliseconds it took.
 */
async function timeStylesheetEdit(page: Page, probe: string): Promise<number> {
	const token = `check-${process.pid}-${Date.now()}`;
	await page.evaluate(() => Reflect.set(window, 'previewCheckSamePage', true));
	const started = performance.now();
	writeFileSync(probe, `\n:root {\n\t--wobble-preview-check: ${token};\n}\n`);
	await page.waitForFunction(
		(expected) =>
			getComputedStyle(document.documentElement)
				.getPropertyValue('--wobble-preview-check')
				.trim() === expected,
		token,
		{ polling: 20, timeout: 30_000 }
	);
	const took = Math.round(performance.now() - started);
	if (!(await page.evaluate(() => Reflect.get(window, 'previewCheckSamePage')))) {
		throw new Error('The stylesheet edit reloaded the page instead of updating it.');
	}
	return took;
}

/** The `--check` run: 0 when the screen shows, resets and takes a stylesheet edit, else 1. */
export async function runCheck(
	scenario: Scenario,
	timeout?: number,
	options: ScreenOptions = {}
): Promise<0 | 1> {
	let preview: Awaited<ReturnType<typeof openScenario>> | undefined;
	try {
		preview = await openScenario(scenario, { ...options, headless: true });
		await preview.open(timeout);
		await preview.reset();
		const took = await timeStylesheetEdit(preview.page, preview.probe);
		console.log(`Stylesheet edit reached the open page in ${took} ms, without a reload.`);
		if (preview.misses.size > 0) return 1;
		console.log('The screen opened and reset.');
		return 0;
	} catch (error) {
		console.error(error instanceof Error ? error.message : error);
		return 1;
	} finally {
		await preview?.close();
	}
}

/** Keeps the window open until it is closed; Enter starts the screen over. */
async function runWindow(scenario: Scenario, options: ScreenOptions): Promise<0> {
	const preview = await openScenario(scenario, { ...options, headless: false });
	const closed = new Promise((resolve) => preview.page.once('close', resolve));
	// A screen that does not show stays open: hot reload is how it gets fixed.
	const report = (error: Error) => console.error(error.message);
	await preview.open().catch(report);
	console.log(`${preview.url}${scenario.path}\nPress Enter to reset the data. Ctrl+C to stop.`);

	let resetting = false;
	const input = createInterface({ input: process.stdin });
	input.on('line', async () => {
		if (resetting) return;
		resetting = true;
		await preview
			.reset()
			.then(() => console.log('Data reset.'))
			.catch(report);
		resetting = false;
	});

	await closed;
	input.close();
	await preview.close();
	return 0;
}

async function main(args: string[]): Promise<number> {
	const names = readdirSync(scenarioDir)
		.filter((file) => file.endsWith('.ts'))
		.map((file) => file.slice(0, -'.ts'.length))
		.sort();
	const usage = [
		'Usage: npm run preview:scenario -- <name> [--check]',
		...settingFlags.map(({ flag, allowed }) => `  [--${flag} ${allowed.join('|')}]`),
		'  [--viewport WIDTHxHEIGHT]',
		`Available scenarios: ${names.join(', ')}`
	].join('\n');

	let name: string;
	let check: boolean;
	let options: ScreenOptions;
	try {
		const text = { type: 'string' } as const;
		const { values, positionals } = parseArgs({
			args,
			allowPositionals: true,
			options: {
				check: { type: 'boolean' },
				viewport: text,
				...Object.fromEntries(settingFlags.map(({ flag }) => [flag, text]))
			}
		});
		options = screenOptions(values);
		if (positionals.length !== 1 || !names.includes(positionals[0]!)) throw new Error();
		name = positionals[0]!;
		check = values.check === true;
	} catch (error) {
		const reason = error instanceof Error && error.message ? `${error.message}\n` : '';
		console.error(`${reason}${usage}`);
		return 1;
	}
	const { scenario } = (await import(new URL(`${name}.ts`, scenarioDir).href)) as {
		scenario: Scenario;
	};
	return check ? runCheck(scenario, undefined, options) : runWindow(scenario, options);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
	main(process.argv.slice(2)).then(
		(code) => process.exit(code),
		(error) => {
			console.error(error instanceof Error ? error.message : error);
			process.exit(1);
		}
	);
}
