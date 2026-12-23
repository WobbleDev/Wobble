// `npm run preview:scenario -- <name> [--check]`: opens one prepared screen from
// e2e/scenarios/ on Vite with hot reload. Enter resets the data and reloads the screen.
// Most scenarios have every `/api` request answered by the browser mock (no Rust core, no
// database). One with `shimEnv` needs the real core: it builds wobble-dev-shim and runs it on a
// temporary database that is removed on exit, and Enter also rebuilds it after a Rust edit.
// `--check` does it without a window: open, reset once, time a stylesheet edit, exit 0 or 1.
// `--density`, `--language`, `--theme` and `--reduced-motion` save that app setting with the
// scenario's data; `--viewport 1024x640` sizes the page.
// Needs a Node that strips TypeScript types (22.18+ or 24), like verify.mjs.
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import {
	existsSync,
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
import {
	chromium,
	request as playwrightRequest,
	type APIRequestContext,
	type BrowserContext,
	type Page
} from '@playwright/test';
import { createServer, type Plugin, type ProxyOptions } from 'vite';
import { activateWorksite, followActiveWorksite } from '../e2e/api.ts';
import { createMockBackend, createMockRequest } from '../e2e/mock-api.ts';
import { installMockRoutes } from '../e2e/mock-routes.ts';
import { ownedShim, type CoreScenario } from '../e2e/owned-shim.ts';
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

/** Seeds the scenario's data through `request`, then saves the chosen app settings. */
async function seed(scenario: Scenario, request: APIRequestContext, options: ScreenOptions) {
	await scenario.build(request);
	// One setting per write, as the core accepts them.
	for (const { option, setting } of settingFlags) {
		if (options[option] === undefined) continue;
		const saved = await request.put('/api/settings', { data: { [setting]: options[option] } });
		if (!saved.ok()) throw new Error(`Could not save ${setting}: ${await saved.text()}`);
	}
}

/** What answers `/api` for one open preview. */
type Source = {
	proxy: ProxyOptions;
	/** Puts the browser in front of the data, once, before the first screen. */
	connect(context: BrowserContext): Promise<void>;
	/** Anything a reset needs that can fail, done while the old screen still works. */
	prepare(): Promise<void>;
	/** Starts the data over. The page is blank meanwhile. */
	reset(context: BrowserContext): Promise<void>;
	/** A copy of everything it holds. */
	dataset(): unknown;
	/** The real core's process and files, when there is one. */
	core(): { url: string; database: string; directory: string; pid: number } | undefined;
	misses: Set<string>;
	close(): Promise<void>;
};

/** The browser mock. Ids count up, so every build is identical. */
async function mockSource(scenario: Scenario, options: ScreenOptions): Promise<Source> {
	const seeded = async () => {
		let count = 0;
		const backend = createMockBackend(() => `preview-${++count}`);
		await seed(scenario, createMockRequest(backend), options);
		return backend;
	};
	let backend = await seeded();
	const misses = new Set<string>();
	return {
		// Only the window has the mock. A request from anywhere else, such as this server's
		// link opened in another browser, gets a 404 and never reaches a running core.
		proxy: {
			target: `http://127.0.0.1:${process.env.WOBBLE_SHIM_PORT ?? 4173}`,
			bypass: () => false
		},
		async connect(context) {
			await activateWorksite(context, backend.worksite.id);
			await installMockRoutes(
				context,
				{
					worksite: backend.worksite,
					handle: (...args) => backend.handle(...args)
				},
				misses,
				(miss) => console.error(`599 ${miss}: the mock does not know this request`)
			);
		},
		async prepare() {},
		async reset() {
			backend = await seeded();
		},
		dataset: () => backend.handle('GET', '/api/dataset').body,
		core: () => undefined,
		misses,
		async close() {}
	};
}

/** Builds the dev shim, unless a test runner has already built the one to use. */
async function buildShim(): Promise<void> {
	if (process.env.WOBBLE_E2E_SHIM) return;
	const cargo = spawn('cargo', ['build', '-p', 'wobble-dev-shim'], {
		cwd: root,
		stdio: 'inherit',
		// One job unless told otherwise, as the other scripts do, for small laptops.
		env: { ...process.env, CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS ?? '1' }
	});
	const [code] = await once(cargo, 'exit');
	if (code !== 0) throw new Error('cargo build -p wobble-dev-shim failed.');
}

/** A real core of this preview's own: its own process, port and temporary database. */
async function coreSource(scenario: CoreScenario, options: ScreenOptions): Promise<Source> {
	const named = process.env.WOBBLE_DB_PATH;
	if (named && existsSync(named)) {
		throw new Error(
			'WOBBLE_DB_PATH names an existing database. This preview only uses one that it makes ' +
				'itself and removes afterwards, so unset WOBBLE_DB_PATH.'
		);
	}
	await buildShim();

	const start = async () => {
		const app = await ownedShim(playwrightRequest, undefined, scenario.shimEnv);
		// Ctrl+C ends the process without `close()`.
		process.once('exit', app.disposeSync);
		const dispose = async () => {
			await app.dispose();
			process.off('exit', app.disposeSync);
		};
		try {
			await app.start();
			const worksite = await app.createWorksite();
			await seed(scenario, app.request, options);
			console.log(
				`Real core at ${app.url}, process ${app.pid}, temporary database ${app.database}`
			);
			return { app, worksite, dispose };
		} catch (error) {
			await dispose();
			throw error;
		}
	};

	let core = await start();
	let proxy: ProxyOptions | undefined;
	const connect = (context: BrowserContext) => activateWorksite(context, core.worksite.id);
	return {
		proxy: {
			target: core.app.url,
			changeOrigin: true,
			// Kept, because a reset starts a shim on another port.
			configure: (_server, live) => {
				proxy = live;
			}
		},
		async connect(context) {
			await connect(context);
			await followActiveWorksite(context);
		},
		prepare: buildShim,
		async reset(context) {
			await core.dispose();
			core = await start();
			proxy!.target = core.app.url;
			await connect(context);
		},
		dataset: async () => (await core.app.request.get('/api/dataset')).json(),
		core: () => ({
			url: core.app.url,
			database: core.app.database,
			directory: core.app.directory,
			pid: core.app.pid!
		}),
		misses: new Set(),
		close: () => core.dispose()
	};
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

/** Starts Vite and Chromium with the scenario's data behind `/api`. `open()` shows the screen. */
export async function openScenario(
	scenario: Scenario | CoreScenario,
	{ headless, ...options }: ScreenOptions & { headless: boolean }
) {
	const source =
		'shimEnv' in scenario
			? await coreSource(scenario, options)
			: await mockSource(scenario, options);
	const closers: (() => unknown)[] = [() => source.close()];
	/** Stops whatever has started, last first. */
	const close = async () => {
		while (closers.length > 0) await closers.pop()!();
	};

	try {
		const port = await freePort();
		const probe = stylesheetProbe();
		closers.push(() => probe.remove());
		const server = await createServer({
			root,
			configFile: `${root}vite.config.ts`,
			plugins: [probe.plugin],
			server: {
				host: '127.0.0.1',
				port,
				strictPort: true,
				proxy: { '/api': source.proxy }
			}
		});
		closers.push(() => server.close());
		await server.listen();
		const url = `http://127.0.0.1:${port}`;
		const browser = await chromium.launch({ headless });
		closers.push(() => browser.close());
		const context = await browser.newContext({
			baseURL: url,
			// A window a person can resize; a fixed desktop size without one.
			viewport: options.viewport ?? (headless ? { width: 1440, height: 900 } : null)
		});
		await context.addInitScript(() => {
			window.wobbleSkipSplash = true;
		});
		await source.connect(context);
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
			misses: source.misses,
			open,
			dataset: source.dataset,
			core: source.core,
			async reset() {
				await source.prepare();
				// Leave the screen first, so a save still on its way cannot land in the fresh data.
				await page.goto('about:blank');
				await source.reset(context);
				await open();
			},
			close
		};
	} catch (error) {
		await close();
		throw error;
	}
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

/** What the page complains about, so that a check which fails only now and then says why. */
function pageTroubles(page: Page): string[] {
	const seen: string[] = [];
	page.on('console', (m) => m.type() === 'error' && seen.push(`console: ${m.text()}`));
	page.on('pageerror', (error) => seen.push(`page error: ${error.message}`));
	page.on('requestfailed', (r) => seen.push(`failed: ${r.url()} ${r.failure()?.errorText}`));
	page.on('response', (r) => r.status() >= 400 && seen.push(`${r.status()}: ${r.url()}`));
	return seen;
}

/** The `--check` run: 0 when the screen shows, resets and takes a stylesheet edit, else 1. */
export async function runCheck(
	scenario: Scenario,
	timeout?: number,
	options: ScreenOptions = {}
): Promise<0 | 1> {
	let preview: Awaited<ReturnType<typeof openScenario>> | undefined;
	let troubles: string[] = [];
	try {
		preview = await openScenario(scenario, { ...options, headless: true });
		troubles = pageTroubles(preview.page);
		await preview.open(timeout);
		await preview.reset();
		const took = await timeStylesheetEdit(preview.page, preview.probe);
		console.log(`Stylesheet edit reached the open page in ${took} ms, without a reload.`);
		if (preview.misses.size > 0) return 1;
		console.log('The screen opened and reset.');
		return 0;
	} catch (error) {
		console.error(error instanceof Error ? error.message : error);
		if (preview) {
			const text = await preview.page.innerText('body', { timeout: 1000 }).catch(() => '');
			console.error(`Page ${preview.page.url()} reads: ${text.slice(0, 300) || '(nothing)'}`);
			console.error(troubles.slice(-20).join('\n') || 'The page reported no errors.');
		}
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
	const rebuilds = 'shimEnv' in scenario ? ' and rebuild the core' : '';
	console.log(
		`${preview.url}${scenario.path}\nPress Enter to reset the data${rebuilds}. Ctrl+C to stop.`
	);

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
	// Exit on a signal, so the `exit` cleanups run; without this Vite or Playwright might not.
	for (const [signal, code] of [
		['SIGHUP', 129],
		['SIGINT', 130],
		['SIGTERM', 143]
	] as const) {
		process.once(signal, () => process.exit(code));
	}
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
