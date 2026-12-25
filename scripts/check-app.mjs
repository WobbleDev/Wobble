#!/usr/bin/env node
/**
 * Drives the real app window unattended and runs one check from `scripts/app-checks/` in it.
 *
 *   npm run check:app -- <check> [--save <file>] [--compare <file>] [check options]
 *
 * The app is built with plain `cargo build --release`, so it loads its page from the `devUrl`
 * in `tauri.conf.json`. This script serves the built frontend there with one script tag added,
 * and starts the app with its home, database and logs in a new temporary folder, which it
 * deletes afterwards. Progress goes to stderr and the results, as JSON, to stdout
 * (`npm run -s` keeps npm's own lines out of it). On Linux, run it under `xvfb-run`, which
 * merges the two streams, so take the results from `--save` there.
 *
 * `--save` also writes the results to a file. `--compare` reads such a file and exits 1 when a
 * position or size in `layout` differs from it by more than 1 px.
 *
 * A check module exports:
 * - `run(app)`, run here in Node, which launches the app as often as it needs to and returns
 *   the results (see `createApp` below for what `app` offers);
 * - `page(check, config)`, run inside the app's web view on every page load of a launch (see
 *   `runtime` below). It returns the launch's result, or `undefined` when it is reloading.
 *   It is sent to the page as text, so it can use nothing from outside its own body;
 * - optionally `examples`, the wobble-core examples to build for `app.example`.
 *
 * A message starting `stop:` means the run could not be trusted: do not work around it.
 */
import { execFile, execFileSync, spawn } from 'node:child_process';
import {
	closeSync,
	cpSync,
	existsSync,
	lstatSync,
	mkdirSync,
	mkdtempSync,
	openSync,
	readFileSync,
	realpathSync,
	rmSync,
	statSync,
	writeFileSync
} from 'node:fs';
import { createServer } from 'node:http';
import { connect } from 'node:net';
import { cpus, homedir, release, tmpdir, totalmem } from 'node:os';
import { basename, dirname, extname, isAbsolute, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { calls } from '../e2e/calls.ts';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const buildDir = join(root, 'build');
const targetDir = resolve(root, process.env.CARGO_TARGET_DIR ?? 'target');
const port = Number(
	new URL(JSON.parse(readFileSync(join(root, 'src-tauri/tauri.conf.json'), 'utf8')).build.devUrl)
		.port
);
const loopbacks = ['127.0.0.1', '::1'];
const contentTypes = {
	'.css': 'text/css',
	'.html': 'text/html; charset=utf-8',
	'.js': 'text/javascript',
	'.json': 'application/json',
	'.png': 'image/png',
	'.svg': 'image/svg+xml',
	'.txt': 'text/plain',
	'.woff2': 'font/woff2'
};

const log = (message) => process.stderr.write(`check:app: ${message}\n`);

/* Everything below that starts with `runtime` runs in the web view, not here. */

/** Wraps a check's `page` function with what it needs to drive the app. */
function runtime(config, page, calls) {
	/** The action of `e2e/calls.ts` that a request of the app's is. */
	const nameOf = (method, path) =>
		Object.keys(calls).find((name) =>
			new RegExp(`^${calls[name].replace(':id', '[^/]+')}$`).test(`${method} ${path}`)
		);
	const nativeFetch = window.fetch.bind(window);
	const requests = [];
	// The app's calls to the core go through `fetch`, with the command's arguments as the body.
	window.fetch = async (input, init) => {
		const url = String(input instanceof Request ? input.url : input);
		const isApiRequest = url.startsWith('ipc://localhost/api_request');
		const isCall = url.startsWith('ipc://localhost/call');
		if (!isApiRequest && !isCall) return nativeFetch(input, init);
		const body = JSON.parse(init.body);
		const name = isCall ? body.request.action : nameOf(body.method, body.path);
		const entry = { name, sent: performance.now(), replied: 0 };
		requests.push(entry);
		const response = await nativeFetch(input, init);
		entry.replied = performance.now();
		return response;
	};

	const send = (message) =>
		nativeFetch('/__check/report', { method: 'POST', body: JSON.stringify(message) });
	const invoke = (command, args) => window.__TAURI_INTERNALS__.invoke(command, args);

	const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
	const requireVisible = () => {
		if (document.visibilityState !== 'visible') {
			throw new Error(
				`stop: the window is ${document.visibilityState}, so frames are not drawn. Is it covered?`
			);
		}
	};
	const frame = () =>
		new Promise((done, fail) => {
			const timer = setTimeout(
				() => fail(new Error('stop: no frame was drawn for 10 s. Is the window covered?')),
				10_000
			);
			requestAnimationFrame(() => {
				clearTimeout(timer);
				done();
			});
		});
	async function waitFor(what, test, timeout = 30_000) {
		const end = performance.now() + timeout;
		for (;;) {
			const found = test();
			if (found) return found;
			if (performance.now() > end) throw new Error(`Timed out waiting for ${what}.`);
			await frame();
		}
	}
	/** The time just after the first frame drawn while `test` holds. */
	async function firstFrame(what, test, timeout = 30_000) {
		const end = performance.now() + timeout;
		for (;;) {
			await frame();
			requireVisible();
			if (test()) break;
			if (performance.now() > end) throw new Error(`Timed out waiting for ${what}.`);
		}
		// Still before this frame is drawn; a message posted now arrives after it.
		return new Promise((done) => {
			const channel = new MessageChannel();
			channel.port1.onmessage = () => done(performance.now());
			channel.port2.postMessage(0);
		});
	}
	/** Sends the page events of one mouse click. */
	function click(element) {
		const box = element.getBoundingClientRect();
		const at = {
			bubbles: true,
			cancelable: true,
			composed: true,
			view: window,
			button: 0,
			// A real click counts itself. With 0 the menu trigger takes it for a keyboard click.
			detail: 1,
			clientX: box.x + box.width / 2,
			clientY: box.y + box.height / 2
		};
		const pointer = { ...at, pointerId: 1, pointerType: 'mouse', isPrimary: true };
		element.dispatchEvent(new PointerEvent('pointerdown', { ...pointer, buttons: 1 }));
		element.dispatchEvent(new MouseEvent('mousedown', { ...at, buttons: 1 }));
		element.dispatchEvent(new PointerEvent('pointerup', pointer));
		element.dispatchEvent(new MouseEvent('mouseup', at));
		element.dispatchEvent(new MouseEvent('click', at));
	}
	/** One action through the app's own command, which must succeed. */
	async function api(name, input, worksite) {
		const [method, path] = calls[name].split(' ');
		if (path === '/call') {
			const request = { action: name, input: input ?? null, worksite: worksite ?? null };
			const reply = await invoke('call', { request });
			if (!('value' in reply)) throw new Error(`${name} answered ${JSON.stringify(reply)}`);
			return reply.value;
		}
		const headers = [['content-type', 'application/json']];
		if (worksite) headers.push(['x-wobble-worksite', worksite]);
		const reply = await invoke('api_request', {
			method,
			path,
			query: '',
			headers,
			body: input === undefined ? null : JSON.stringify(input)
		});
		if (reply.status >= 300) {
			throw new Error(`${name} answered ${reply.status}: ${JSON.stringify(reply.body)}`);
		}
		return reply.body;
	}

	const check = { api, click, firstFrame, frame, requests, requireVisible, sleep, waitFor };

	window.addEventListener('DOMContentLoaded', async () => {
		try {
			await send({ loaded: true });
			const result = await page(check, config);
			if (result === undefined) return;
			await send({ result });
		} catch (error) {
			// WebKit's stack does not repeat the message, so send both.
			await send({ error: `${error?.message ?? error}\n${error?.stack ?? ''}` });
		}
		await invoke('exit_app');
	});
}

/* The rest runs here, in Node. */

function parseArguments(argv) {
	const [name, ...rest] = argv;
	const options = {};
	for (let index = 0; index < rest.length; index += 2) {
		const flag = rest[index];
		if (!flag.startsWith('--') || rest[index + 1] === undefined) {
			throw new Error(`Expected --option value pairs, got ${rest.slice(index).join(' ')}.`);
		}
		options[flag.slice(2)] = rest[index + 1];
	}
	if (!name || name.startsWith('-')) {
		throw new Error('Usage: npm run check:app -- <check> [--save <file>] [--compare <file>]');
	}
	return { name, options };
}

function listening(host) {
	return new Promise((done) => {
		const socket = connect({ host, port });
		socket.once('connect', () => {
			socket.destroy();
			done(true);
		});
		socket.once('error', () => done(false));
	});
}

/** Where `path` really is: every link followed, also above a file that is not there yet. */
function realLocation(path) {
	try {
		lstatSync(path);
	} catch {
		return join(realLocation(dirname(path)), basename(path));
	}
	// Throws for a link to nowhere, which would be created wherever it points.
	return realpathSync(path);
}

/** Throws unless `path`, with its links followed, is inside `folder`: no one's real database. */
function requireInside(folder, path) {
	let inside = '';
	try {
		inside = relative(realpathSync(folder), realLocation(resolve(path)));
	} catch {
		// Refused below.
	}
	if (!inside || inside.startsWith('..') || isAbsolute(inside)) {
		throw new Error(`Refusing to use ${path}: it is outside ${folder}, or links out of it.`);
	}
}

/**
 * Connections of one process group that leave this machine, or null without `lsof`. The group
 * holds the app and, on Linux, the web view's processes. macOS starts those from `launchd`,
 * outside the group, so there only the app's own process is seen.
 */
function remoteConnections(processGroup) {
	return new Promise((done) => {
		execFile(
			'lsof',
			['-nP', '-a', '-g', String(processGroup), '-i', '-F', 'n'],
			(error, stdout) => {
				if (error?.code === 'ENOENT') return done(null);
				// lsof also exits 1 when nothing matches.
				done(
					stdout
						.split('\n')
						.filter((line) => line.startsWith('n') && line.includes('->'))
						.map((line) => line.split('->')[1])
						.filter((peer) => !/^(127\.|\[::1\]|localhost)/.test(peer))
				);
			}
		);
	});
}

function killGroup(child) {
	try {
		process.kill(-child.pid, 'SIGKILL');
	} catch {
		// Already gone.
	}
}

/**
 * The local server the app loads its page from, and the launches that use it.
 *
 * A check's `run(app)` gets:
 * - `options`: the command line's `--option value` pairs;
 * - `database(name)`: a path for a new database in the temporary folder;
 * - `copyDatabase(path, name)`: a copy of a closed database, under a new path;
 * - `launch({ database, config })`: starts the app on that database, runs `page` with
 *   `config`, waits for the app to quit and returns what `page` returned;
 * - `example(name, command, database, ...args)`: runs a built example on a database and parses
 *   the JSON it prints.
 *
 * The helpers that take a database refuse one outside the temporary folder.
 */
function createApp(runDir, check, options) {
	const binary = join(targetDir, 'release', 'wobble-tauri');
	let current = null;
	let network =
		process.platform === 'darwin'
			? "the app's own process, checked with lsof at the end of each launch; not the web view's"
			: 'checked with lsof at the end of each launch';

	function serve(request, response) {
		const { pathname } = new URL(request.url, 'http://localhost');
		const reply = (status, type, body) => {
			response.writeHead(status, { 'content-type': type, 'cache-control': 'no-store' });
			response.end(body);
		};
		if (pathname === '/__check/page.js') {
			return reply(
				200,
				'text/javascript',
				`(${runtime})(${JSON.stringify(current?.config ?? null)}, ${check.page}, ${JSON.stringify(calls)});`
			);
		}
		if (pathname === '/__check/report' && request.method === 'POST') {
			const chunks = [];
			request.on('data', (chunk) => chunks.push(chunk));
			request.on('end', async () => {
				await current?.receive(JSON.parse(Buffer.concat(chunks).toString()));
				reply(200, 'text/plain', 'ok');
			});
			return;
		}
		let file = join(buildDir, decodeURIComponent(pathname));
		if (relative(buildDir, file).startsWith('..')) return reply(404, 'text/plain', 'Not found');
		if (!existsSync(file) || !statSync(file).isFile()) {
			if (extname(file)) return reply(404, 'text/plain', 'Not found');
			file = join(buildDir, 'index.html');
		}
		let body = readFileSync(file);
		if (extname(file) === '.html') {
			const html = body.toString();
			if (!html.includes('<head>')) throw new Error('The built page has no <head> to add to.');
			body = html.replace('<head>', '<head><script src="/__check/page.js"></script>');
		}
		reply(200, contentTypes[extname(file)] ?? 'application/octet-stream', body);
	}

	const servers = [];
	async function start() {
		for (const host of loopbacks) {
			if (await listening(host)) throw new Error(`stop: port ${port} is already in use.`);
		}
		for (const host of loopbacks) {
			const server = createServer(serve);
			await new Promise((done, fail) => {
				server.once('error', (error) => {
					// A machine without IPv6 has no `::1` for the app to reach instead.
					if (error.code === 'EADDRNOTAVAIL' || error.code === 'EAFNOSUPPORT') done();
					else fail(new Error(`stop: cannot serve on ${host}:${port}: ${error.message}`));
				});
				server.listen(port, host, () => {
					servers.push(server);
					done();
				});
			});
		}
	}

	function launch({ database, config, timeout = 10 * 60_000 }) {
		requireInside(runDir, database);
		const home = join(runDir, 'home');
		mkdirSync(home, { recursive: true });
		const env = {
			...process.env,
			HOME: home,
			WOBBLE_DB_PATH: database,
			WOBBLE_LOG_DIR: join(runDir, 'logs')
		};
		// These would put the app's files outside the temporary home.
		for (const name of ['XDG_CACHE_HOME', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME', 'XDG_STATE_HOME']) {
			delete env[name];
		}
		// macOS frameworks, the web view's storage among them, ignore HOME but follow this.
		if (process.platform === 'darwin') env.CFFIXED_USER_HOME = home;

		const output = join(runDir, 'app.log');
		const logFile = openSync(output, 'a');
		const child = spawn(binary, [], { env, detached: true, stdio: ['ignore', logFile, logFile] });
		closeSync(logFile);

		return new Promise((done, fail) => {
			let loaded = false;
			let outcome = null;
			const tail = () => readFileSync(output, 'utf8').split('\n').slice(-15).join('\n');
			const finish = (error, result) => {
				clearTimeout(loadTimer);
				clearTimeout(timer);
				killGroup(child);
				current = null;
				if (error) fail(error);
				else done(result);
			};
			const loadTimer = setTimeout(
				() => finish(new Error(`stop: the page did not load within 60 s.\n${tail()}`)),
				60_000
			);
			const timer = setTimeout(
				() => finish(new Error(`stop: the page did not report back in time.\n${tail()}`)),
				timeout
			);
			current = {
				config,
				child,
				async receive(message) {
					if (message.loaded) {
						loaded = true;
						clearTimeout(loadTimer);
						return;
					}
					const connections = await remoteConnections(child.pid);
					if (connections === null) network = 'not checked: lsof is not installed';
					outcome = connections?.length
						? { error: `stop: the app contacted the network: ${connections.join(', ')}` }
						: message;
					// The page now quits the app. Do not wait for ever if it cannot.
					setTimeout(() => killGroup(child), 15_000).unref();
				}
			};
			child.once('error', (error) => finish(error));
			child.once('exit', (code, signal) => {
				if (outcome?.error) finish(new Error(outcome.error));
				else if (outcome) finish(null, outcome.result);
				else {
					const when = loaded ? 'before the page reported back' : 'before the page loaded';
					finish(new Error(`The app quit ${when} (${signal ?? code}).\n${tail()}`));
				}
			});
		});
	}

	return {
		options,
		start,
		launch,
		database(name) {
			const path = join(runDir, 'data', name, 'workers.sqlite');
			requireInside(runDir, path);
			mkdirSync(dirname(path), { recursive: true });
			return path;
		},
		copyDatabase(path, name) {
			requireInside(runDir, path);
			const copy = join(runDir, 'data', name, basename(path));
			requireInside(runDir, copy);
			cpSync(dirname(path), dirname(copy), {
				recursive: true,
				// The files beside the database too: a copy keeps its links.
				filter: (from) => {
					requireInside(runDir, from);
					return true;
				}
			});
			return copy;
		},
		example(name, command, database, ...args) {
			requireInside(runDir, database);
			// A file the example writes, for one.
			for (const path of args.filter((arg) => isAbsolute(arg))) requireInside(runDir, path);
			return JSON.parse(
				execFileSync(join(targetDir, 'release', 'examples', name), [command, database, ...args], {
					cwd: runDir,
					encoding: 'utf8',
					maxBuffer: 64 * 1024 * 1024
				})
			);
		},
		network: () => network,
		stop() {
			if (current?.child) killGroup(current.child);
			for (const server of servers) {
				server.close();
				server.closeAllConnections();
			}
		}
	};
}

function buildEverything(check) {
	const env = { ...process.env };
	// A build that has a Dropbox key could reach Dropbox.
	delete env.WOBBLE_DROPBOX_CLIENT_ID;
	const build = (command, args) => {
		log(`${command} ${args.join(' ')}`);
		execFileSync(command, args, { cwd: root, env, stdio: ['ignore', 2, 2] });
	};
	build('npm', ['run', 'build']);
	build('cargo', ['build', '--release', '-p', 'wobble-tauri']);
	for (const example of check.examples ?? []) {
		build('cargo', [
			...['build', '--release', '-p', 'wobble-core'],
			...['--features', 'test-fixtures', '--example', example]
		]);
	}
}

/** The names in `layout` whose position or size moved by more than 1 px. */
function layoutDifferences(before = {}, after = {}) {
	const names = new Set([...Object.keys(before), ...Object.keys(after)]);
	return [...names].filter((name) =>
		['x', 'y', 'width', 'height'].some(
			// Written so that a missing box, or a missing side, also counts.
			(side) => !(Math.abs(before[name]?.[side] - after[name]?.[side]) <= 1)
		)
	);
}

function machine() {
	return {
		platform: process.platform,
		release: release(),
		arch: process.arch,
		cpu: cpus()[0]?.model,
		cores: cpus().length,
		memoryGB: Math.round(totalmem() / 2 ** 30),
		node: process.version
	};
}

const git = (...args) => execFileSync('git', args, { cwd: root, encoding: 'utf8' }).trim();

async function main(argv) {
	const { name, options } = parseArguments(argv);
	const file = join(root, 'scripts', 'app-checks', `${name}.js`);
	if (!existsSync(file)) throw new Error(`There is no check named ${name} (${file}).`);
	const check = await import(pathToFileURL(file).href);
	const baseline = options.compare ? JSON.parse(readFileSync(options.compare, 'utf8')) : null;
	const header = {
		check: name,
		commit: git('rev-parse', 'HEAD'),
		uncommittedChanges: git('status', '--porcelain') !== '',
		// The results go on a public issue, so no home folder, which names its owner.
		command: `npm run check:app -- ${argv.join(' ')}`.replaceAll(homedir(), '~'),
		machine: machine(),
		startedAt: new Date().toISOString()
	};

	const runDir = mkdtempSync(join(tmpdir(), 'wobble-check-app-'));
	const app = createApp(runDir, check, options);
	const cleanUp = () => {
		app.stop();
		rmSync(runDir, { recursive: true, force: true });
	};
	for (const signal of ['SIGHUP', 'SIGINT', 'SIGTERM']) {
		process.once(signal, () => {
			cleanUp();
			process.exit(130);
		});
	}

	try {
		// Before the build, so a port in use is reported at once.
		await app.start();
		buildEverything(check);
		const results = await check.run(app);
		const report = { ...header, network: app.network(), ...results };
		const json = `${JSON.stringify(report, null, '\t')}\n`;
		process.stdout.write(json);
		if (options.save) writeFileSync(options.save, json);
		if (baseline) {
			const moved = layoutDifferences(baseline.layout, report.layout);
			if (!baseline.layout || moved.length) {
				throw new Error(
					baseline.layout
						? `Moved or resized by more than 1 px: ${moved.join(', ')}.`
						: `${options.compare} has no layout to compare with.`
				);
			}
			log(`layout matches ${options.compare}`);
		}
	} finally {
		cleanUp();
	}
}

main(process.argv.slice(2)).catch((error) => {
	log(error.message);
	process.exitCode = 1;
});
