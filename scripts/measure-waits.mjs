#!/usr/bin/env node
// Measures how long a developer waits between an edit and an answer (#424): builds, checks,
// tests and hot updates in a private clone of one commit. Meant to run unattended. It only
// writes under `--dir` (and holds the machine-wide heavy lock of scripts/heavy-lock.sh).
// Standalone on purpose: copied out with `git show` and run from anywhere.
// Needs Node 22.18+, git, cargo and perl; runs on macOS and Linux.
// Usage: node measure-waits.mjs --source <checkout> --commit <sha> --dir <new folder>
//          [--only group,…] [--skip step,…] [--samples <most>] [--quick] [--until <ISO time>] [--floor-gb 8]
//          [--history <checkout>] [--small-target]
//        `--small-target` leaves debug info out of every build outside the `rust` group, to save disk.
//        node measure-waits.mjs --report <results.json>
import { execFileSync, spawn } from 'node:child_process';
import {
	appendFileSync,
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	realpathSync,
	renameSync,
	rmSync,
	statfsSync,
	writeFileSync
} from 'node:fs';
import { createServer } from 'node:net';
import { cpus, homedir, loadavg, tmpdir, totalmem } from 'node:os';
import { join, relative, resolve, sep } from 'node:path';
import { parseArgs } from 'node:util';

// `rust` first: it needs no node_modules, so its large builds have the most disk to themselves.
const groupNames = [
	'rust',
	'setup',
	'visual',
	'focused-unit',
	'steps',
	'servers',
	'focused-browser',
	'verify',
	'app',
	'worktrees',
	'merge',
	'history'
];

// [free disk the step may use in GB, estimated minutes for all its samples]
const shimGb = process.argv.includes('--small-target') ? 0.9 : 2.2;
const cost = {
	'npm-ci': [0.8, 3],
	'vite-cold': [0.2, 3],
	'vite-warm-start': [0.2, 3],
	'css-hot-edit': [0.1, 2],
	'class-hot-edit': [0.1, 2],
	'unit-cold': [0.1, 3],
	'unit-warm': [0.1, 2],
	i18n: [0.1, 3],
	substep: [0.1, 4],
	'whole-cold': [0.1, 6],
	'whole-warm': [0.1, 12],
	'shim-cold-1job': [2.2, 25],
	'shim-cold-default-jobs': [2.2, 10],
	'shim-edit': [0.3, 4],
	'rust-test-cold': [0.6, 8],
	'rust-test-edit': [0.3, 4],
	'shim-after-test': [0.2, 4],
	'shim-start': [0.1, 1],
	'vite-preview-start': [0.1, 1],
	'ui-edit': [0.1, 8],
	'core-edit': [0.3, 12],
	'verify-ts-cold': [0.3, 20],
	'verify-ts': [0.3, 40],
	'verify-css': [0.3, 40],
	'verify-rust-cold': [12, 45],
	'verify-rust': [3, 45],
	'tauri-cold': [process.argv.includes('--small-target') ? 2 : 4, 15],
	'tauri-edit': [0.5, 5],
	'worktree-create': [0.3, 2],
	'worktree-shim-noedit': [0.6, 15],
	'worktree-shim-own-copy': [shimGb, 15],
	merge: [0.3, 75]
};
const commandTimeoutMin = 90;

const args = parseArgs({
	options: Object.fromEntries([
		...[
			'source',
			'commit',
			'dir',
			'only',
			'skip',
			'samples',
			'until',
			'floor-gb',
			'history',
			'report'
		].map((name) => [name, { type: 'string' }]),
		...['quick', 'small-target'].map((name) => [name, { type: 'boolean' }])
	])
}).values;

const median = (values) => {
	const sorted = [...values].sort((a, b) => a - b);
	const half = sorted.length >> 1;
	return sorted.length % 2 ? sorted[half] : (sorted[half - 1] + sorted[half]) / 2;
};
const round = (value) => Math.round(value * 100) / 100;
const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'));

if (args.report) {
	console.log(report(readJson(args.report)));
	process.exit(0);
}

function usage(message) {
	console.error(message);
	process.exit(2);
}
if (!args.source || !args.commit || !args.dir) usage('--source, --commit and --dir are required.');
const only = args.only?.split(',') ?? groupNames;
for (const name of only) {
	if (!groupNames.includes(name)) usage(`Unknown group "${name}". Use: ${groupNames.join(', ')}.`);
}
const skip = args.skip?.split(',') ?? [];
const until = args.until ? Date.parse(args.until) : Infinity;
if (Number.isNaN(until)) usage('--until is not a time.');
const floorGb = Number(args['floor-gb'] ?? 8);
const quick = args.quick === true;
const smallTarget = args['small-target'] === true;
const darwin = process.platform === 'darwin';

const marker = '.wobble-waits';
let dir = resolve(args.dir);
if (existsSync(dir) && !existsSync(join(dir, marker)) && readdirSync(dir).length > 0) {
	usage(`${dir} exists and was not made by this script.`);
}
mkdirSync(dir, { recursive: true });
dir = realpathSync(dir);
writeFileSync(join(dir, marker), '');
const repo = join(dir, 'repo');
const tmp = join(dir, 'tmp');
const logs = join(dir, 'logs');
const linkWrapper = join(dir, 'linkwrap', 'cc');
const childModule = join(dir, 'visual-child.mjs');
const resultsFile = join(dir, 'results.json');
for (const folder of [tmp, logs, join(dir, 'linkwrap')]) mkdirSync(folder, { recursive: true });
if (tmp.length > 60)
	console.log(`Note: TMPDIR is ${tmp.length} characters; sockets in it may break.`);

/** Deletes, only ever under `--dir`. */
function remove(path) {
	if (!resolve(path).startsWith(dir + sep)) throw new Error(`Refusing to delete ${path}`);
	rmSync(path, { recursive: true, force: true });
}

const results = existsSync(resultsFile)
	? readJson(resultsFile)
	: { meta: {}, runs: [], facts: {}, steps: {}, editCounter: 0 };
const home = homedir();
function save() {
	let text = JSON.stringify(results, null, '\t');
	for (const [path, name] of [
		[dir, '$DIR'],
		[realpathSync(home), '~'],
		[home, '~']
	]) {
		if (path.length > 1) text = text.replaceAll(path, name);
	}
	writeFileSync(`${resultsFile}.tmp`, text + '\n');
	renameSync(`${resultsFile}.tmp`, resultsFile);
}

const freeGb = () => {
	const { bavail, bsize } = statfsSync(dir);
	return (bavail * bsize) / 1e9;
};
const sizeGb = (path) =>
	existsSync(path)
		? (Number(execFileSync('du', ['-sk', path], { encoding: 'utf8' }).split('\t')[0]) * 1024) / 1e9
		: 0;
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const output = (command, commandArgs, options) => {
	try {
		return execFileSync(command, commandArgs, {
			encoding: 'utf8',
			stdio: ['ignore', 'pipe', 'ignore'],
			...options
		}).trim();
	} catch {
		return null;
	}
};

// Stopping: every command has its own process group; only those groups are ever signalled.
const running = new Set();
const held = new Map();
let aborting = false;
let lock;
let run;

const groupAlive = (pgid) => {
	try {
		return (process.kill(-pgid, 0), true);
	} catch {
		return false;
	}
};

/** The process groups under `pid`, which tools such as Playwright start for their servers. */
function groupsUnder(pid) {
	const table = (output('ps', ['-A', '-o', 'pid=,ppid=,pgid=']) ?? '')
		.split('\n')
		.map((line) => line.trim().split(/\s+/).map(Number));
	const family = new Set([pid]);
	for (let size = 0; size !== family.size;) {
		size = family.size;
		for (const [child, parent] of table) if (family.has(parent)) family.add(child);
	}
	const groups = new Set([pid]);
	for (const [child, , group] of table) if (family.has(child)) groups.add(group);
	groups.delete(process.pid);
	return [...groups];
}

async function stopGroup(pid) {
	const groups = groupsUnder(pid);
	const signal = (name) => {
		for (const group of groups) {
			try {
				process.kill(-group, name);
			} catch {
				// Already gone.
			}
		}
	};
	if (!groups.some(groupAlive)) return;
	signal('SIGINT');
	for (let waited = 0; waited < 100 && groups.some(groupAlive); waited++) await sleep(100);
	signal('SIGKILL');
}

function restoreFiles() {
	for (const [file, text] of held) writeFileSync(file, text);
	held.clear();
}

async function abort(code, why) {
	if (aborting) return;
	aborting = true;
	console.log(`Stopping: ${why}`);
	await Promise.all([...running].map((child) => stopGroup(child.pid)));
	restoreFiles();
	if (run) {
		run.stopped = why;
		finishRun(code);
	}
	console.log(`Clean up with: rm -rf ${dir}`);
	process.exit(code);
}
for (const [signal, code] of [
	['SIGHUP', 129],
	['SIGINT', 130],
	['SIGTERM', 143]
]) {
	process.on(signal, () => abort(code, signal));
}
process.on('exit', () => {
	restoreFiles();
	if (lock) rmSync(lock, { recursive: true, force: true });
});
process.stdout.on('error', () => {});

// Children see a clean build environment and keep temporary files inside `--dir`.
const env = Object.fromEntries(
	Object.entries(process.env).filter(
		([name]) =>
			!/^(WOBBLE_|RUST_TEST_THREADS$|RUSTFLAGS$|RUSTC_WRAPPER$)/.test(name) &&
			(!name.startsWith('CARGO_') || /^CARGO_(HOME$|HTTP_|NET_|REGISTR)/.test(name))
	)
);
const realCc = output('which', ['cc']) ?? '/usr/bin/cc';
Object.assign(env, {
	TMPDIR: tmp,
	WOBBLE_HEAVY_LOCK_HELD: '1',
	NO_COLOR: '1',
	// Found on PATH, not set as Cargo's linker: that would mark every crate as changed.
	PATH: `${join(dir, 'linkwrap')}:${process.env.PATH}`
});

writeFileSync(
	linkWrapper,
	`#!/usr/bin/perl
use strict;
use Time::HiRes qw(time);
my $out = '';
my @all = map { if (/^\\@(.*)/s && open(my $f, '<', $1)) { my @l = <$f>; chomp @l; @l } else { $_ } } @ARGV;
for (0 .. $#all - 1) { $out = $all[$_ + 1] if $all[$_] eq '-o' }
my $start = time;
# By full path: gcc finds its own parts from the name it was called by.
system { '${realCc}' } '${realCc}', @ARGV;
my $status = $?;
if ($ENV{WAITS_LINK_LOG} && $out ne '' && !grep(/^-[cES]$/, @all) && open(my $log, '>>', $ENV{WAITS_LINK_LOG})) {
	printf $log "%.3f\\t%.3f\\t%s\\n", $start, time - $start, $out;
}
exit($status & 127 ? 128 + ($status & 127) : $status >> 8);
`,
	{ mode: 0o755 }
);

writeFileSync(
	childModule,
	`// Written by measure-waits.mjs: opens the preview scenario of the clone and times edits in it.
import { writeFileSync, readFileSync } from 'node:fs';
import { createInterface } from 'node:readline';
import { pathToFileURL } from 'node:url';

const { repo, viewport, token } = JSON.parse(process.argv[2]);
const load = (path) => import(pathToFileURL(repo + '/' + path).href);
const say = (message) => console.log('@@' + JSON.stringify(message));
const { openScenario } = await load('scripts/preview-scenario.ts');
const { scenario } = await load('e2e/scenarios/workers-filtered.ts');
const preview = await openScenario(scenario, { headless: true, viewport });
const { page } = preview;
say({ event: 'ready' });
await preview.open();

const read = (kind) => {
	if (kind === 'css')
		return getComputedStyle(document.documentElement).getPropertyValue('--waits-probe').trim();
	const head = document.querySelector('thead th[data-pin="name"]');
	return head ? getComputedStyle(head).boxShadow : '';
};
const until = (kind, value, same) =>
	page.waitForFunction(
		([source, what, expected, equal]) => {
			const now = new Function('return ' + source)()(what);
			return equal ? now === expected : now !== expected && (what === 'css' || now.includes('inset'));
		},
		[read.toString(), kind, value, same],
		{ polling: 20, timeout: 30_000 }
	);
if (token) await until('css', token, true);
const overflow = await page.evaluate(
	() => document.querySelector('[data-testid="workers-scroll-viewport"]')?.dataset.overflow
);
say({ event: 'shown', overflow });

for await (const line of createInterface({ input: process.stdin })) {
	const { kind, file, find, replace, expected } = JSON.parse(line);
	const original = readFileSync(file, 'utf8');
	try {
		if (original.split(find).length !== 2) throw new Error('find must occur exactly once');
		if (kind === 'class') await until(kind, 'none', false);
		const before = await page.evaluate(read, kind);
		await page.evaluate(() => (window.waitsSamePage = true));
		const started = performance.now();
		writeFileSync(file, original.replace(find, () => replace));
		await until(kind, expected ?? before, expected !== undefined);
		const ms = performance.now() - started;
		const samePage = await page.evaluate(() => window.waitsSamePage === true);
		writeFileSync(file, original);
		await until(kind, before, true);
		say({ event: 'edited', ms, samePage });
	} catch (error) {
		writeFileSync(file, original);
		say({ event: 'edited', error: error.message });
	}
}
await preview.close();
process.exit(0);
`
);

// Commands.
let currentLog = join(logs, 'start.log');

/** Starts a command in its own process group; `done` resolves when it has exited. */
function start(command, commandArgs, options = {}) {
	if (aborting) return { done: new Promise(() => {}) };
	const { cwd = repo, extra, onLine, input, timeoutMin = commandTimeoutMin } = options;
	const lines = [];
	const log = currentLog;
	const started = performance.now();
	const child = spawn(command, commandArgs, {
		cwd,
		env: { ...env, ...extra },
		stdio: [input ? 'pipe' : 'ignore', 'pipe', 'pipe'],
		detached: true
	});
	running.add(child);
	const timer = setTimeout(
		() => abort(4, `timeout: ${command} ${commandArgs.join(' ')}`),
		timeoutMin * 60_000
	);
	const push = (line) => {
		const clean = line.replace(/\x1b\[[0-9;]*m/g, ''); // eslint-disable-line no-control-regex
		lines.push(clean);
		appendFileSync(log, clean + '\n');
		onLine?.(clean, performance.now() - started);
	};
	for (const stream of [child.stdout, child.stderr]) {
		let rest = '';
		stream.setEncoding('utf8');
		stream.on('data', (chunk) => {
			const parts = (rest + chunk).split('\n');
			rest = parts.pop();
			parts.forEach(push);
		});
		stream.on('end', () => rest && push(rest));
	}
	const closed = new Promise((done) => child.once('close', done));
	const done = new Promise((settle) => {
		const finish = async (exit) => {
			const ms = performance.now() - started;
			clearTimeout(timer);
			// Whatever it left behind, so that nothing runs into the next sample.
			await stopGroup(child.pid);
			await Promise.race([closed, sleep(2000)]);
			running.delete(child);
			if (!aborting) settle({ ms, exit, ok: exit === 0, output: lines.join('\n') });
		};
		child.once('error', (error) => {
			push(error.message);
			finish(127);
		});
		child.once('exit', (code, signal) => finish(code ?? signal));
	});
	return { child, done };
}
const sh = (command, options) => start('/bin/sh', ['-c', command], options).done;
/** A command as `npm run` would see it. */
const withBin = () => ({ PATH: `${join(repo, 'node_modules', '.bin')}:${env.PATH}` });

async function must(command, options) {
	const done = await sh(command, options);
	if (!done.ok) throw new Error(`"${command}" failed (${done.exit}); see ${currentLog}`);
	return done;
}

const freePort = () =>
	new Promise((done) => {
		const server = createServer();
		server.listen(0, '127.0.0.1', () => {
			const { port } = server.address();
			server.close(() => done(port));
		});
	});

function failedNames(text) {
	const names = new Set();
	for (const line of text.split('\n')) {
		const match =
			/^test (\S+) \.\.\. FAILED/.exec(line) ??
			/^\s*(?:×|✗)\s+(.+?)(?:\s+\d+ms)?$/.exec(line) ??
			/^\s*FAIL\s+(.+ > .+)$/.exec(line) ??
			/^\s*✘\s+\d+\s+(.+?)(?:\s+\([\d.]+m?s\))?$/.exec(line);
		if (match) names.add(match[1]);
	}
	return [...names];
}
const passedNames = (text) =>
	[...text.matchAll(/^(?:test (\S+) \.\.\. ok|\s*✓\s+(.+? > .+?)(?:\s+\d+ms)?)$/gm)].map(
		(match) => match[1] ?? match[2]
	);

// Edits to the clone, always undone.
const table = 'src/lib/features/workers/data-table/data-table.svelte';
const phoneTs = 'src/lib/features/workers/phone.ts';
const phoneRs = 'crates/wobble-core/src/phone.rs';
const rustHead = 'fn format_phone_digits(digits: &str) -> String {';
const edits = {
	css: [
		'src/routes/styles/design-system.css',
		'\t--z0: oklch(0.275 0 0);',
		(n) => `\t--waits-probe: t${n};\n\t--z0: oklch(0.275 0 0);`
	],
	class: [table, 'inset_-1px_0_0_var(--rule)', (n) => `inset_-1.0${n}px_0_0_var(--rule)`],
	ts: [
		phoneTs,
		"value.replace(/\\D/g, '');",
		(n) => `value.replace(/\\D/g, '').slice(0, ${1000 + n});`
	],
	rust: [phoneRs, rustHead, (n) => `${rustHead}\n    debug_assert!(digits.len() < ${1000 + n});`]
};
const plants = {
	ts: [phoneTs, 'if (digits.length <= 3) {', 'if (digits.length <= 2) {'],
	rust: [phoneRs, '"({}) {}-{}"', '"({}) {}.{}"'],
	class: [table, '[data-overflow=true]_[data-pin=name]', '[data-overflow=yes]_[data-pin=name]']
};

function hold(file) {
	const path = join(repo, file);
	if (!held.has(path)) held.set(path, readFileSync(path, 'utf8'));
	return path;
}
async function edit(file, find, replaceWith, work) {
	const path = hold(file);
	const text = held.get(path);
	if (text.split(find).length !== 2) throw new Error(`Not exactly one "${find}" in ${file}`);
	writeFileSync(
		path,
		text.replace(find, () => replaceWith)
	);
	try {
		return await work();
	} finally {
		writeFileSync(path, text);
		held.delete(path);
	}
}
const nextEdit = () => ++results.editCounter;

// Guards and records.
const wakeTime = () => (darwin ? output('sysctl', ['-n', 'kern.waketime']) : null);
function idleSeconds() {
	if (!darwin) return undefined;
	const nanos = /"HIDIdleTime" = (\d+)/.exec(output('ioreg', ['-c', 'IOHIDSystem']) ?? '')?.[1];
	return nanos ? Number(nanos) / 1e9 : undefined;
}

let group;

/**
 * One step: `work(n)` does one sample and returns `{ms, ok, exit, …}`. `edit` names an edit that
 * is in place around each sample; `plant` a regression to run once, which must fail.
 */
async function measure(id, options, work) {
	const { needGb, before, after } = options;
	const planned = options.samples ?? 1;
	const samples = quick ? 1 : Math.min(planned, Number(args.samples ?? planned));
	const estimateMin = (options.estimateMin * samples) / planned;
	// A step left out on request keeps what an earlier run measured.
	if (skip.includes(id) && results.steps[id]) return;
	const step = (results.steps[id] = {
		group,
		command: options.command,
		cold: options.cold ?? false,
		needGb,
		estimateMin,
		samples: [],
		failedRuns: 0,
		discardedForSleep: 0,
		...options.info
	});
	const free = freeGb();
	if (skip.includes(id)) {
		step.skipped = 'asked';
	} else if (free - needGb < floorGb) {
		step.skipped = `disk: ${round(free)} GB free, needs ${round(needGb + floorGb)}`;
	} else if (Date.now() + estimateMin * 60_000 > until) {
		step.skipped = 'time';
	}
	if (step.skipped) {
		console.log(`${new Date().toISOString()} ${id} skipped (${step.skipped})`);
		return save();
	}
	step.lowestFreeGb = round(free);
	const watch = setInterval(() => {
		const now = freeGb();
		step.lowestFreeGb = Math.min(step.lowestFreeGb, round(now));
		if (now < floorGb) {
			step.stopped = `disk: under ${floorGb} GB free`;
			abort(3, step.stopped);
		}
	}, 5000);
	let count = 0;
	const logName = () => join(logs, `${id.replace(/[^\w.-]+/g, '-')}-${count}.log`);
	const inEdit = (kind, work) => {
		if (!kind) return work(count);
		const n = nextEdit();
		const [file, find, replace] = edits[kind];
		return edit(file, find, replace(n), () => work(n));
	};

	async function sample() {
		for (let slept = 0; ;) {
			count++;
			currentLog = logName();
			writeFileSync(currentLog, '');
			const load = round(loadavg()[0]);
			const startedAt = new Date().toISOString();
			const woke = wakeTime();
			const done = await inEdit(options.edit, work);
			if (wakeTime() !== woke) {
				step.discardedForSleep++;
				if (slept++ < 2) continue;
				return true;
			}
			const idleS = idleSeconds();
			delete done.output;
			const record = {
				...done,
				ms: Math.round(done.ms),
				startedAt,
				load,
				idleS,
				userActive: idleS === undefined ? undefined : idleS < done.ms / 1000,
				log: relative(dir, currentLog)
			};
			step.samples.push(record);
			if (!record.ok) step.failedRuns++;
			summarize(step);
			save();
			console.log(
				`${new Date().toISOString()} ${id} #${count} ${(record.ms / 1000).toFixed(2)} s` +
					`, ${round(freeGb())} GB free` +
					(record.ok ? '' : ` FAILED (${record.exit}) ${record.log}`)
			);
			return record.ok;
		}
	}
	const spread = () =>
		step.samples.some((s) => s.ok && Math.abs(s.ms - step.medianMs) > step.medianMs * 0.25);

	try {
		currentLog = logName();
		writeFileSync(currentLog, '');
		await before?.();
		for (let index = 0; index < samples; index++) {
			if (!(await sample())) await sample();
		}
		for (let more = 0; more < 2 && estimateMin < 5 && spread(); more++) await sample();
		step.unstable = spread();
		if (options.plant && !(quick && (group === 'verify' || group === 'merge'))) {
			count++;
			currentLog = logName();
			writeFileSync(currentLog, '');
			const [file, find, replace] = plants[options.plant];
			const done = await edit(file, find, replace, () => work(nextEdit()));
			const failing = done.failing ?? failedNames(done.output ?? '');
			step.planted = {
				ms: Math.round(done.ms),
				exit: done.exit,
				// A run that fails without naming a test failed for some other reason.
				caught: !done.ok && failing.length > 0,
				failing,
				log: relative(dir, currentLog)
			};
			console.log(
				`${new Date().toISOString()} ${id} planted: ${step.planted.caught ? 'caught' : 'NOT CAUGHT'}`
			);
		}
	} catch (error) {
		step.error = error.message;
		console.log(`${new Date().toISOString()} ${id} error: ${error.message}`);
	} finally {
		clearInterval(watch);
		try {
			await after?.();
		} catch (error) {
			step.error ??= error.message;
		}
		save();
	}
}

function summarize(step) {
	const good = step.samples.filter((sample) => sample.ok).map((sample) => sample.ms);
	if (good.length === 0) return;
	Object.assign(step, {
		medianMs: median(good),
		minMs: Math.min(...good),
		maxMs: Math.max(...good)
	});
}

// Prerequisites, untimed, for when an earlier group was not selected.
const inRepo = (path) => join(repo, path);
async function ensureModules() {
	if (!existsSync(inRepo('node_modules/.package-lock.json'))) await must('npm ci');
}
async function ensureBuild() {
	await ensureModules();
	const built = ['build/index.html', '.svelte-kit/output/server'].every((p) =>
		existsSync(inRepo(p))
	);
	if (!built) await must('npm run build');
}
const shimBuild = 'cargo build -p wobble-dev-shim';
const oneJob = { CARGO_BUILD_JOBS: '1' };

// Cargo, with what it rebuilt, how long each unit and each link took.
const cargoFlags = '--timings --message-format=json-render-diagnostics';
async function cargo(command, { cwd = repo, extra = oneJob, warm = false } = {}) {
	const linkLog = `${currentLog}.link`;
	remove(linkLog);
	const done = await sh(`${command} ${cargoFlags}`, {
		cwd,
		extra: { ...extra, WAITS_LINK_LOG: linkLog }
	});
	const rebuilt = [];
	for (const line of done.output.split('\n')) {
		if (!line.startsWith('{')) continue;
		let message;
		try {
			message = JSON.parse(line);
		} catch {
			continue;
		}
		if (message.reason !== 'compiler-artifact' || message.fresh) continue;
		const [path, fragment = ''] = message.package_id.split('#');
		const name = fragment.includes('@') ? fragment.split('@')[0] : path.split('/').pop();
		rebuilt.push(`${name} (${message.target.kind[0]})`);
	}
	let units = [];
	const timings = join(cwd, 'target/cargo-timings/cargo-timing.html');
	if (done.ok && existsSync(timings)) {
		const data = /const UNIT_DATA = (\[[\s\S]*?\n\]);/.exec(readFileSync(timings, 'utf8'))?.[1];
		units = JSON.parse(data ?? '[]')
			.filter((unit) => unit.duration > 0)
			.map((unit) => ({
				unit: `${unit.name}${unit.target ?? ''}`.trim(),
				s: round(unit.duration)
			}))
			.sort((a, b) => b.s - a.s);
		if (!warm) units = units.filter((u, index) => index < 15 || u.unit.startsWith('wobble'));
	}
	const links = existsSync(linkLog)
		? readFileSync(linkLog, 'utf8')
				.trim()
				.split('\n')
				.map((line) => line.split('\t'))
		: [];
	const total = (list) => round(list.reduce((sum, [, seconds]) => sum + Number(seconds), 0));
	const final = links.filter(([, , out]) =>
		/(^|\/)(wobble_dev_shim|wobble-dev-shim|wobble_tauri|wobble-tauri|core)(-[0-9a-f]+)?$/.test(out)
	);
	return {
		...done,
		rebuilt,
		units,
		linkS: total(links),
		finalLinkS: total(final),
		compileS: warm ? round(done.ms / 1000 - total(links)) : undefined
	};
}

// The groups.
const groups = {};

groups.setup = async () => {
	await measure(
		'npm-ci',
		{ command: 'npm ci', cold: true, needGb: cost['npm-ci'][0], estimateMin: cost['npm-ci'][1] },
		() => sh('npm ci')
	);
	results.facts.nodeModulesGb = round(sizeGb(inRepo('node_modules')));
};

const need = (key) => ({ needGb: cost[key][0], estimateMin: cost[key][1] });
/** The same, plus the dev shim's first build where the step will have to make it. */
const needShim = (key) => ({
	needGb: cost[key][0] + (existsSync(inRepo('target/debug/wobble-dev-shim')) ? 0 : shimGb),
	estimateMin: cost[key][1]
});
const clearVite = () => {
	if (!existsSync(inRepo('node_modules'))) return;
	for (const name of readdirSync(inRepo('node_modules'))) {
		if (name.startsWith('.vite')) remove(inRepo(`node_modules/${name}`));
	}
};

async function clearCaches() {
	for (const path of ['.eslintcache', 'node_modules/.cache', '.svelte-kit']) remove(inRepo(path));
	clearVite();
	// Untimed: `lint` alone does not generate the route types that knip needs.
	await must('npx svelte-kit sync');
}

/** The preview scenario in its own process; `next(event)` waits for what it says. */
function preview(config) {
	const waiting = [];
	const said = [];
	let marks = {};
	const { child, done } = start(
		process.execPath,
		[childModule, JSON.stringify({ repo, ...config })],
		{
			input: true,
			onLine(line, ms) {
				if (!line.startsWith('@@')) return;
				const message = { ...JSON.parse(line.slice(2)), at: ms };
				marks = { ...marks, [message.event]: ms };
				if (waiting.length) waiting.shift()(message);
				else said.push(message);
			}
		}
	);
	let exited;
	done.then((result) => {
		exited = result;
		waiting.splice(0).forEach((resolveNext) => resolveNext(undefined));
	});
	const next = async () => {
		const message =
			said.shift() ?? (exited ? undefined : await new Promise((done) => waiting.push(done)));
		if (!message) throw new Error(`The preview process ended (${exited?.exit}); see its log.`);
		return message;
	};
	return {
		next,
		send: (message) => child.stdin.write(JSON.stringify(message) + '\n'),
		async close() {
			child.stdin.end();
			await done;
		}
	};
}

async function viteStart(id, cold) {
	await measure(
		id,
		{
			command: 'openScenario(workers-filtered) until the CSS token shows',
			cold,
			samples: cold ? 3 : 5,
			edit: 'css',
			...need(id),
			info: { targetPresent: existsSync(inRepo('target')) },
			async before() {
				await ensureModules();
				if (cold) return;
				const screen = preview({});
				await screen.next();
				await screen.next();
				await screen.close();
			}
		},
		async (n) => {
			if (cold) {
				clearVite();
				remove(inRepo('.svelte-kit'));
				await must('npx svelte-kit sync');
				// Every sample starts from the messages as install, check, test and build leave them.
				// Without this only the first pays for Vite recompiling them, about twice the rest.
				await must('npm run i18n:compile');
			}
			const screen = preview({ token: `t${n}` });
			try {
				const ready = await screen.next();
				const shown = await screen.next();
				return {
					ms: shown.at,
					ok: true,
					exit: 0,
					phases: { readyMs: Math.round(ready.at), shownMs: Math.round(shown.at - ready.at) }
				};
			} catch (error) {
				return { ms: 0, ok: false, exit: error.message };
			} finally {
				await screen.close();
			}
		}
	);
}

async function hotEdit(id, kind, viewport) {
	let screen;
	await measure(
		id,
		{
			command: `write ${edits[kind][0]} until the open page shows it`,
			samples: 10,
			...need(id),
			async before() {
				await ensureModules();
				screen = preview({ viewport });
				await screen.next();
				const shown = await screen.next();
				if (viewport) results.facts.tableOverflowsAt600 = shown.overflow;
				hold(edits[kind][0]);
			},
			async after() {
				await screen?.close();
				restoreFiles();
			}
		},
		async () => {
			const n = nextEdit();
			const [file, find, replace] = edits[kind];
			screen.send({
				kind,
				file: inRepo(file),
				find,
				replace: replace(n),
				expected: kind === 'css' ? `t${n}` : undefined
			});
			const done = await screen.next();
			const ok = !done.error && done.samePage;
			return { ms: done.ms ?? 0, ok, exit: done.error ?? (ok ? 0 : 'the page reloaded') };
		}
	);
}

groups.visual = async () => {
	await viteStart('vite-cold', true);
	await viteStart('vite-warm-start', false);
	await hotEdit('css-hot-edit', 'css');
	await hotEdit('class-hot-edit', 'class', { width: 600, height: 700 });
};

groups['focused-unit'] = async () => {
	const command = 'npx vitest run src/lib/features/workers/phone.spec.ts --reporter=verbose';
	for (const [id, cold] of [
		['unit-cold', true],
		['unit-warm', false]
	]) {
		await measure(
			id,
			{
				command,
				cold,
				samples: cold ? 3 : 5,
				edit: 'ts',
				plant: cold ? undefined : 'ts',
				...need(id),
				async before() {
					await ensureModules();
					if (!cold) await must(command);
				}
			},
			async () => {
				if (cold) {
					clearVite();
					remove(inRepo('node_modules/.cache'));
				}
				const done = await sh(command);
				return { ...done, names: passedNames(done.output) };
			}
		);
	}
};

/** The `&&` parts of a package.json script, following `npm run` into other scripts. */
function parts(scripts, name) {
	const expand = (script) =>
		script.split(' && ').flatMap((part) => {
			const inner = /^npm run (\S+)(?: -- (.*))?$/.exec(part);
			if (!inner) return [part];
			const list = parts(scripts, inner[1]);
			if (inner[2]) list[list.length - 1] += ` ${inner[2]}`;
			return list;
		});
	return [`pre${name}`, name].flatMap((key) => (scripts[key] ? expand(scripts[key]) : []));
}

groups.steps = async () => {
	const { scripts } = readJson(inRepo('package.json'));
	const substeps = new Set(['lint', 'check', 'test', 'build'].flatMap((n) => parts(scripts, n)));
	for (const command of substeps) {
		const words = command.split(' ').filter((word) => !word.includes('='));
		const name =
			words[0] === 'node'
				? words[1].replace(/^scripts\/|\.mjs$/g, '')
				: words[0] === 'inlang' || words[0] === 'paraglide-js' || words[0] === 'svelte-kit'
					? `${words[0]} ${words[1]}`
					: words[0];
		await measure(
			`sub: ${name}`,
			{
				command,
				samples: 3,
				edit: 'ts',
				...need('substep'),
				async before() {
					await ensureModules();
					await sh(command, { extra: withBin() });
				}
			},
			() => sh(command, { extra: withBin() })
		);
	}
	await measure(
		'i18n:compile',
		{ command: 'npm run i18n:compile', samples: 5, ...need('i18n'), before: ensureModules },
		() => sh('npm run i18n:compile')
	);
	for (const command of ['npm run lint', 'npm run check', 'npm test', 'npm run build']) {
		await measure(
			`${command} (cold)`,
			{ command, cold: true, ...need('whole-cold'), before: ensureModules },
			async () => {
				await clearCaches();
				return sh(command);
			}
		);
		await measure(
			`${command} (warm)`,
			{ command, samples: 3, edit: 'ts', ...need('whole-warm'), before: ensureModules },
			() => sh(command)
		);
	}
};

const targetGb = () => round(sizeGb(inRepo('target')));

async function shimCold(id, samples, extra) {
	await measure(
		id,
		{
			command: `${extra.CARGO_BUILD_JOBS ? 'CARGO_BUILD_JOBS=1 ' : ''}${shimBuild}`,
			cold: true,
			samples,
			...need(id),
			before: () => must('cargo fetch --locked')
		},
		async () => {
			remove(inRepo('target'));
			const free = freeGb();
			const done = await cargo(shimBuild, { extra });
			return { ...done, targetGb: targetGb(), freeUsedGb: round(free - freeGb()) };
		}
	);
}

groups.rust = async () => {
	await shimCold('shim-cold-1job', 3, oneJob);
	await shimCold('shim-cold-default-jobs', 2, {});
	results.facts.targetShimGb = targetGb();
	const settle = () => must(shimBuild, { extra: oneJob });
	await measure(
		'shim-edit',
		{
			command: `CARGO_BUILD_JOBS=1 ${shimBuild}`,
			samples: 5,
			edit: 'rust',
			...need('shim-edit'),
			before: settle
		},
		() => cargo(shimBuild, { warm: true })
	);
	const testCommand = 'cargo test -p wobble-core --test core phone_numbers';
	const testRun = async (warm) => {
		const done = await cargo(testCommand, {
			extra: { ...oneJob, RUST_TEST_THREADS: '1' },
			warm
		});
		return { ...done, names: passedNames(done.output) };
	};
	const command = `CARGO_BUILD_JOBS=1 RUST_TEST_THREADS=1 ${testCommand}`;
	await measure(
		'rust-test-cold',
		{ command, cold: true, ...need('rust-test-cold'), before: settle },
		() => testRun(false)
	);
	await measure(
		'rust-test-edit',
		{ command, samples: 5, edit: 'rust', plant: 'rust', ...need('rust-test-edit') },
		() => testRun(true)
	);
	await measure(
		'shim-after-test',
		{
			command: `CARGO_BUILD_JOBS=1 ${shimBuild} (after the test run, no edit)`,
			samples: 3,
			...need('shim-after-test'),
			// So that the first sample does not pay for the restore of the last edit.
			async before() {
				await testRun(true);
				await settle();
			}
		},
		async () => {
			await testRun(true);
			return cargo(shimBuild, { warm: true });
		}
	);
	results.facts.targetShimAndTestGb = targetGb();
};

/** Time from spawn until `url` answers, then stops the server. */
async function serverStart(command, commandArgs, url, extra) {
	const started = performance.now();
	const { child, done } = start(command, commandArgs, { extra });
	let exited;
	done.then((result) => (exited = result));
	while (!exited && performance.now() - started < 60_000) {
		try {
			if ((await fetch(url, { signal: AbortSignal.timeout(2000) })).ok) {
				const ms = performance.now() - started;
				await stopGroup(child.pid);
				await done;
				return { ms, ok: true, exit: 0 };
			}
		} catch {
			// Not listening yet.
		}
		await sleep(20);
	}
	await stopGroup(child.pid);
	return { ms: performance.now() - started, ok: false, exit: (await done).exit };
}

groups.servers = async () => {
	await measure(
		'shim-start',
		{
			command: 'target/debug/wobble-dev-shim until /workers answers',
			samples: 5,
			...needShim('shim-start'),
			async before() {
				await ensureBuild();
				await must(shimBuild, { extra: oneJob });
			}
		},
		async (n) => {
			const port = await freePort();
			return serverStart(
				inRepo('target/debug/wobble-dev-shim'),
				[],
				`http://127.0.0.1:${port}/workers`,
				{
					WOBBLE_DB_PATH: join(tmp, `shim-start-${process.pid}-${n}.sqlite`),
					WOBBLE_SHIM_PORT: String(port),
					WOBBLE_SYNC_FIXTURE: '1',
					WOBBLE_STATIC_DIR: 'build'
				}
			);
		}
	);
	await measure(
		'vite-preview-start',
		{
			command: 'npx vite preview until /workers answers',
			samples: 5,
			...need('vite-preview-start'),
			before: ensureBuild
		},
		async () => {
			const port = String(await freePort());
			return serverStart(
				'npx',
				['vite', 'preview', '--host', '127.0.0.1', '--port', port, '--strictPort'],
				`http://127.0.0.1:${port}/workers`
			);
		}
	);
};

/** Test names and failures from the Playwright reports of one run directory. */
function browserTests(runDir) {
	const names = [];
	const failing = [];
	const walk = (suite) => {
		for (const spec of suite.specs ?? []) {
			(spec.ok ? names : failing).push(`${spec.file} › ${spec.title}`);
		}
		(suite.suites ?? []).forEach(walk);
	};
	let suites;
	try {
		suites = readJson(join(runDir, 'manifest.json')).suites;
	} catch {
		return { names, failing };
	}
	for (const { suite } of suites) {
		try {
			readJson(join(runDir, suite, 'results.json')).suites.forEach(walk);
		} catch {
			// No report: the suite did not get to its tests.
		}
	}
	return {
		names,
		failing,
		suites: suites.map(({ suite, status, executed, discovered, failed, durationMs }) => ({
			suite,
			status,
			executed,
			discovered,
			failed,
			durationMs: Math.round(durationMs)
		}))
	};
}

// Lines that start a new part of a check, so a run can be split into where its time went.
const partStarts = [
	[/^== (\S+)$/, (m) => m[1]],
	[/^> \S+@\S+ (\S+)$/, (m) => m[1]],
	[/^Checking formatting/, () => 'prettier, eslint, knip'],
	[/^\s*RUN\s+v\d/, () => 'vitest tests'],
	[/^vite v\S+ building .*client/, () => 'vite build'],
	[/Wrote site to/, () => 'after vite build'],
	[/Finished `(dev|test)` profile/, (m) => `after cargo ${m[1]}`],
	[/^\s+Running (?:unittests )?(\S+) \(/, (m) => `run ${m[1]}`],
	[/^\s+Doc-tests (\S+)/, (m) => `doc-tests ${m[1]}`],
	[/^== e2e suite: (\S+)$/, (m) => `suite ${m[1]}`],
	[/^== e2e suite: (\S+) exit=/, (m) => `after suite ${m[1]}`]
];
function timeline() {
	const events = [];
	return {
		onLine(line, ms) {
			for (const [pattern, name] of partStarts) {
				const match = pattern.exec(line);
				if (match) return void events.push({ name: name(match), at: Math.round(ms) });
			}
		},
		/** Each part's name and length; a repeated name is numbered. */
		parts(endMs) {
			const seen = {};
			return [{ name: 'start', at: 0 }, ...events].map(({ name, at }, index, all) => {
				seen[name] = (seen[name] ?? 0) + 1;
				return {
					name: seen[name] > 1 ? `${name} #${seen[name]}` : name,
					ms: Math.round((all[index + 1]?.at ?? endMs) - at)
				};
			});
		}
	};
}

async function e2e(command, extra, n) {
	const runDir = join(tmp, `e2e-${process.pid}-${n}`);
	const port = String(await freePort());
	const times = timeline();
	const done = await sh(command, {
		extra: {
			...extra,
			WOBBLE_E2E_PORT: port,
			WOBBLE_E2E_UI_PORT: String(await freePort()),
			WOBBLE_E2E_RUN_DIR: runDir
		},
		onLine: times.onLine
	});
	return { ...done, ...browserTests(runDir), parts: times.parts(done.ms) };
}

groups['focused-browser'] = async () => {
	const uiFiles = '{"ui":["workers-pinned-name.spec.ts"]}';
	const coreFiles = '{"regular":["workers-contact-import.spec.ts"]}';
	const grep = 'cleans, flags and imports phone numbers';
	await measure(
		'ui-edit',
		{
			command: `WOBBLE_E2E_FILES='${uiFiles}' scripts/e2e-all.sh ui`,
			samples: 3,
			edit: 'class',
			plant: 'class',
			...need('ui-edit'),
			before: ensureModules
		},
		(n) => e2e('scripts/e2e-all.sh ui', { WOBBLE_E2E_FILES: uiFiles }, n)
	);
	await measure(
		'core-edit',
		{
			command: `WOBBLE_E2E_FILES='${coreFiles}' WOBBLE_E2E_GREP='${grep}' scripts/e2e-all.sh regular`,
			samples: 3,
			edit: 'rust',
			plant: 'rust',
			...needShim('core-edit'),
			before: ensureModules
		},
		(n) =>
			e2e('scripts/e2e-all.sh regular', { WOBBLE_E2E_FILES: coreFiles, WOBBLE_E2E_GREP: grep }, n)
	);
};

const evidence = () => inRepo('test-results/verify');
const records = (folder) =>
	existsSync(folder) ? readdirSync(folder).filter((name) => /^verify-.*\.json$/.test(name)) : [];

async function verify() {
	const earlier = new Set(records(evidence()));
	const times = timeline();
	const done = await sh('npm run verify -- --base HEAD', { onLine: times.onLine });
	const name = records(evidence()).find((file) => !earlier.has(file));
	if (!name) return { ...done, ok: false };
	const record = readJson(join(evidence(), name));
	const failing = record.results
		.filter((check) => check.status === 'failed')
		.flatMap((check) => failedNames(readFileSync(inRepo(check.log), 'utf8')));
	return {
		...done,
		failing,
		parts: times.parts(done.ms),
		verdict: record.verdict,
		checks: record.results.map(({ check, status, durationMs, files, e2e: suites }) => ({
			check,
			status,
			durationMs,
			files,
			suites
		}))
	};
}

groups.verify = async () => {
	const command = 'npm run verify -- --base HEAD';
	await measure(
		'verify-css',
		{
			command: `${command} (CSS edit)`,
			samples: 3,
			edit: 'css',
			...needShim('verify-css'),
			async before() {
				await ensureBuild();
				await must(shimBuild, { extra: oneJob });
			}
		},
		verify
	);
	for (const [kind, label] of [
		['ts', 'TS'],
		['rust', 'Rust']
	]) {
		const needed = kind === 'ts' ? needShim : need;
		await measure(
			`verify-${kind}-cold`,
			{
				command: `${command} (${label} edit)`,
				cold: true,
				edit: kind,
				...needed(`verify-${kind}-cold`),
				before: ensureModules
			},
			async () => {
				if (kind === 'rust') remove(inRepo('target'));
				else {
					await clearCaches();
					remove(inRepo('build'));
				}
				return verify();
			}
		);
		await measure(
			`verify-${kind}`,
			{
				command: `${command} (${label} edit)`,
				samples: 3,
				edit: kind,
				plant: kind,
				...needed(`verify-${kind}`),
				before: ensureModules
			},
			verify
		);
	}
	if (!results.steps['verify-rust'].skipped) results.facts.targetAfterVerifyGb = targetGb();
};

/** The app's own build, with all cores as `tauri dev` has it. It opens no window. */
groups.app = async () => {
	const tauri = 'cargo build -p wobble-tauri';
	await measure(
		'tauri-cold',
		{ command: tauri, cold: true, ...need('tauri-cold'), before: ensureBuild },
		() => cargo(tauri, { extra: {} })
	);
	await measure(
		'tauri-edit',
		{ command: tauri, samples: 3, edit: 'rust', ...need('tauri-edit') },
		() => cargo(tauri, { extra: {}, warm: true })
	);
	results.facts.targetAfterTauriGb = targetGb();
};

const second = '.claude/worktrees/second';
async function removeWorktree() {
	if (existsSync(inRepo(second))) await sh(`git worktree remove --force ${second}`);
	remove(inRepo(second));
	await sh('git worktree prune; git branch -D ticket/424-second || true');
}

groups.worktrees = async () => {
	const cwd = inRepo(second);
	const worktreeTarget = join(cwd, 'target');
	const build = async (cold) => {
		if (!existsSync(cwd)) return { ms: 0, ok: false, exit: 'no worktree' };
		if (cold) remove(worktreeTarget);
		const free = freeGb();
		const done = await cargo(shimBuild, { cwd, warm: !cold });
		return {
			...done,
			targetGb: round(sizeGb(worktreeTarget)),
			freeUsedGb: round(free - freeGb())
		};
	};
	await measure(
		'worktree-create',
		{
			command: 'scripts/new-ticket-worktree.sh 424-second <sha>',
			...needShim('worktree-create'),
			async before() {
				await ensureModules();
				await removeWorktree();
				await must('git config core.hooksPath .githooks');
				// Shim only, so that both targets compare like for like.
				remove(inRepo('target'));
				await must(shimBuild, { extra: oneJob });
				results.facts.worktreeBaseTargetGb = targetGb();
			}
		},
		async () => {
			await removeWorktree();
			const free = freeGb();
			const done = await sh(`scripts/new-ticket-worktree.sh 424-second ${results.meta.commit}`);
			return {
				...done,
				freeUsedGb: round(free - freeGb()),
				copiedModules: existsSync(join(cwd, 'node_modules')),
				copiedTarget: existsSync(worktreeTarget)
			};
		}
	);
	await measure(
		'worktree-shim-noedit',
		{ command: `CARGO_BUILD_JOBS=1 ${shimBuild}`, ...need('worktree-shim-noedit') },
		() => build(false)
	);
	await measure(
		'worktree-shim-own-copy',
		{
			command: `rm -rf target && CARGO_BUILD_JOBS=1 ${shimBuild}`,
			cold: true,
			...need('worktree-shim-own-copy'),
			after: removeWorktree
		},
		() => build(true)
	);
	await removeWorktree();
};

groups.merge = async () => {
	await measure(
		'merge',
		{
			command: 'npm run test:e2e:merge',
			samples: 3,
			plant: 'class',
			...needShim('merge'),
			before: ensureModules
		},
		(n) => e2e('npm run test:e2e:merge', {}, n)
	);
};

/** Counts and durations from the verify records of a real checkout. No names leave it. */
groups.history = async () => {
	if (!args.history) return;
	const root = resolve(args.history);
	const worktrees = join(root, '.claude/worktrees');
	const folders = [
		root,
		...(existsSync(worktrees) ? readdirSync(worktrees).map((name) => join(worktrees, name)) : [])
	].map((folder) => join(folder, 'test-results/verify'));
	const verdicts = {};
	const durations = {};
	const firstFailed = {};
	let count = 0;
	let notPassing = 0;
	let unreadable = 0;
	const bump = (into, key) => (into[key] = (into[key] ?? 0) + 1);
	for (const folder of folders) {
		for (const name of records(folder)) {
			try {
				const record = readJson(join(folder, name));
				for (const { check, status, durationMs } of record.results) {
					if (status === 'passed' || status === 'failed') {
						(durations[check] ??= []).push(durationMs);
					}
				}
				count++;
				bump(verdicts, record.verdict);
				if (record.verdict !== 'passed') notPassing++;
				if (record.firstFailure) bump(firstFailed, record.firstFailure.check);
			} catch {
				unreadable++;
			}
		}
	}
	results.history = {
		records: count,
		unreadable,
		notPassing,
		verdicts,
		firstFailed,
		checks: Object.fromEntries(
			Object.entries(durations).map(([check, list]) => [
				check,
				{ runs: list.length, medianMs: median(list) }
			])
		)
	};
};

function report(data) {
	const seconds = (ms) => (ms === undefined || ms === null ? '' : (ms / 1000).toFixed(2));
	const table = (head, rows) =>
		rows.length === 0
			? []
			: [
					'',
					`| ${head.join(' | ')} |`,
					`|${head.map(() => '---').join('|')}|`,
					...rows.map(
						(row) =>
							`| ${row.map((cell) => String(cell ?? '').replaceAll('|', '\\|')).join(' | ')} |`
					)
				];
	const steps = Object.entries(data.steps);
	const out = ['# Waits', ''];
	for (const [key, value] of Object.entries(data.meta)) out.push(`- ${key}: ${value}`);
	for (const entry of data.runs) {
		out.push(
			`- run ${entry.startedAt} to ${entry.finishedAt}: ${entry.groups.join(', ')}` +
				`${entry.quick ? ' (quick)' : ''}, lock wait ${entry.lockWaitS} s, free ` +
				`${entry.freeStartGb} to ${entry.freeEndGb} GB, exit ${entry.exit}` +
				(entry.stopped ? ` (${entry.stopped})` : '') +
				(entry.gitStatus ? `, clone NOT clean: ${entry.gitStatus}` : ', clone clean')
		);
	}
	out.push('', '## Times (seconds)');
	out.push(
		...table(
			['step', 'state', 'command', 'n', 'median', 'min-max', 'unstable', 'failed'],
			steps
				.filter(([, step]) => step.samples.length)
				.map(([id, step]) => [
					id,
					step.cold ? 'cold' : 'warm',
					`\`${step.command}\``,
					step.samples.length,
					seconds(step.medianMs),
					step.medianMs === undefined ? '' : `${seconds(step.minMs)}-${seconds(step.maxMs)}`,
					step.unstable ? 'yes' : '',
					step.failedRuns || ''
				])
		)
	);
	const busy = steps.filter(([, step]) => step.samples.some((s) => s.userActive));
	if (busy.length) out.push('', `User active during: ${busy.map(([id]) => id).join(', ')}`);
	const slept = steps.filter(([, step]) => step.discardedForSleep);
	if (slept.length) {
		out.push(
			'',
			`Discarded for sleep: ${slept.map(([id, s]) => `${id} ${s.discardedForSleep}`).join(', ')}`
		);
	}

	out.push('', '## Rebuilt and link time');
	out.push(
		...table(
			['step', 'units rebuilt', 'which', 'link s', 'final link s', 'wall - link s'],
			steps
				.filter(([, step]) => step.samples.some((s) => s.rebuilt))
				.map(([id, step]) => {
					const good = step.samples.filter((s) => s.ok && s.rebuilt);
					const mid = (key) =>
						good.length && good[0][key] !== undefined ? round(median(good.map((s) => s[key]))) : '';
					const names = good.at(-1)?.rebuilt ?? [];
					const own = names.filter((name) => name.startsWith('wobble'));
					return [
						id,
						mid('rebuilt') === '' ? '' : median(good.map((s) => s.rebuilt.length)),
						names.length > 8 ? `${own.join(', ')}, …` : names.join(', '),
						mid('linkS'),
						mid('finalLinkS'),
						mid('compileS')
					];
				})
		)
	);
	for (const [id, step] of steps) {
		const units = step.samples.find((s) => s.units?.length)?.units;
		if (units && step.cold) {
			out.push(
				'',
				`Slowest units, ${id}: ${units
					.slice(0, 8)
					.map((u) => `${u.unit} ${u.s} s`)
					.join(', ')}`
			);
		}
	}

	out.push('', '## Tests run and planted regressions');
	for (const [id, step] of steps) {
		const names = [...new Set(step.samples.flatMap((s) => s.names ?? []))];
		if (names.length) {
			out.push(
				`- ${id} ran ${names.length}: ${names.slice(0, 6).join('; ')}${names.length > 6 ? '; …' : ''}`
			);
		}
		if (step.planted) {
			const { caught, ms, failing } = step.planted;
			out.push(
				`- ${id} planted: ${caught ? 'caught' : 'NOT CAUGHT'} in ${seconds(ms)} s` +
					(failing.length ? ` by ${failing.slice(0, 5).join('; ')}` : '')
			);
		}
	}

	out.push('', '## Sizes (GB)');
	for (const [key, value] of Object.entries(data.facts)) out.push(`- ${key}: ${value}`);
	for (const [id, step] of steps) {
		const sample = step.samples.findLast((s) => s.ok && s.freeUsedGb !== undefined);
		if (!sample) continue;
		out.push(
			`- ${id}: ${sample.targetGb === undefined ? '' : `target ${sample.targetGb}, `}` +
				`free space used ${sample.freeUsedGb}` +
				(sample.copiedModules === undefined
					? ''
					: `, node_modules copied ${sample.copiedModules}, target copied ${sample.copiedTarget}`)
		);
	}

	const lowest = steps.filter(([, step]) => step.lowestFreeGb !== undefined);
	if (lowest.length) {
		const [id, step] = lowest.reduce((a, b) => (b[1].lowestFreeGb < a[1].lowestFreeGb ? b : a));
		out.push(`- lowest free space: ${step.lowestFreeGb}, during ${id}`);
	}

	out.push('', '## Breakdown (median seconds)');
	const rows = [];
	for (const [id, step] of steps) {
		const good = step.samples.filter((s) => s.ok);
		const parts = new Map();
		const add = (name, ms) => ms !== undefined && parts.set(name, [...(parts.get(name) ?? []), ms]);
		for (const s of good) {
			for (const [name, ms] of Object.entries(s.phases ?? {})) add(name.replace(/Ms$/, ''), ms);
			for (const check of s.checks ?? []) add(check.check, check.durationMs);
			for (const suite of s.suites ?? []) {
				add(`${suite.suite} (${suite.executed}/${suite.discovered})`, suite.durationMs);
			}
			for (const part of s.parts ?? []) if (part.ms >= 500) add(`- ${part.name}`, part.ms);
		}
		for (const [name, list] of parts) rows.push([id, name, seconds(median(list))]);
	}
	out.push(...table(['step', 'part', 'median'], rows));

	if (data.history) {
		const { records: total, notPassing, verdicts, firstFailed, checks } = data.history;
		const list = (object) =>
			Object.entries(object)
				.map(([key, value]) => `${key} ${value}`)
				.join(', ');
		out.push('', '## Verify history');
		out.push(`${total} runs, ${notPassing} not passing. Verdicts: ${list(verdicts)}.`);
		out.push(`Failed first: ${list(firstFailed) || 'none'}.`);
		out.push(
			...table(
				['check', 'runs', 'median s'],
				Object.entries(checks).map(([name, c]) => [name, c.runs, seconds(c.medianMs)])
			)
		);
	}

	const skipped = steps.filter(([, step]) => step.skipped || step.error || step.stopped);
	if (skipped.length) {
		out.push('', '## Skipped and errors');
		for (const [id, step] of skipped) {
			out.push(`- ${id}: ${step.skipped ?? step.stopped ?? step.error}`);
		}
	}
	return out.join('\n');
}

// The run.
async function takeLock() {
	const path = join(process.env.TMPDIR || tmpdir(), 'wobble-heavy.lock');
	const started = Date.now();
	for (let said = false; ;) {
		try {
			mkdirSync(path);
			break;
		} catch (error) {
			if (error.code !== 'EEXIST') throw error;
		}
		let pid = 0;
		try {
			pid = Number(readFileSync(join(path, 'pid'), 'utf8'));
			process.kill(pid, 0);
		} catch (error) {
			if (pid && error.code === 'ESRCH') {
				rmSync(path, { recursive: true, force: true });
				continue;
			}
		}
		if (!said) console.log(`waiting for heavy lock held by ${pid || 'unknown'}`);
		said = true;
		await sleep(5000);
	}
	lock = path;
	writeFileSync(join(path, 'pid'), `${process.pid}\n`);
	return Math.round((Date.now() - started) / 1000);
}

async function prepareClone() {
	const git = (...gitArgs) => execFileSync('git', gitArgs, { cwd: repo, encoding: 'utf8' }).trim();
	const commit = output('git', ['rev-parse', '--verify', `${args.commit}^{commit}`], {
		cwd: resolve(args.source)
	});
	if (!commit) usage(`${args.commit} is not a commit in --source.`);
	if (existsSync(repo) && output('git', ['rev-parse', 'HEAD'], { cwd: repo }) !== commit) {
		remove(repo);
		results.steps = {};
		results.facts = {};
	}
	if (!existsSync(repo)) {
		await must(`git clone --no-checkout '${resolve(args.source)}' repo`, { cwd: dir });
		git('checkout', '--quiet', '--detach', commit);
	}
	// A run that was killed outright may have left an edit.
	git('checkout', '--quiet', '--', '.');
	return { commit, commitDate: git('log', '-1', '--format=%cI') };
}

function machine() {
	const version = (command, flag = '--version') => output(command, [flag]);
	const power = darwin
		? {
				power: output('pmset', ['-g', 'batt'])?.split('\n')[0],
				lowPowerMode: /lowpowermode\s+(\d)/.exec(output('pmset', ['-g']) ?? '')?.[1]
			}
		: {};
	return {
		os: darwin ? output('sw_vers', [])?.replace(/\s*\n/g, ', ') : output('uname', ['-srm']),
		cpu: `${cpus()[0]?.model} x ${cpus().length}`,
		ramGb: round(totalmem() / 1e9),
		node: process.version,
		npm: version('npm'),
		cargo: version('cargo'),
		rustc: version('rustc'),
		...power
	};
}

function finishRun(code) {
	Object.assign(run, {
		finishedAt: new Date().toISOString(),
		freeEndGb: round(freeGb()),
		gitStatus: output('git', ['status', '--porcelain'], { cwd: repo }),
		exit: code
	});
	save();
}

const lockWaitS = await takeLock();
if (darwin) spawn('caffeinate', ['-i', '-w', String(process.pid)], { stdio: 'ignore' }).unref();
const freeStartGb = round(freeGb());
results.meta = { ...(await prepareClone()), date: new Date().toISOString(), ...machine() };
run = {
	startedAt: results.meta.date,
	groups: only,
	quick,
	floorGb,
	lockWaitS,
	freeStartGb
};
results.runs.push(run);
for (const name of groupNames) {
	if (!only.includes(name)) continue;
	group = name;
	if (smallTarget && name !== 'rust' && !env.CARGO_PROFILE_DEV_DEBUG) {
		env.CARGO_PROFILE_DEV_DEBUG = '0';
		if (!results.facts.smallTarget) remove(join(repo, 'target'));
		results.facts.smallTarget = true;
	}
	try {
		await groups[name]();
	} catch (error) {
		results.steps[name] = { group: name, samples: [], error: error.message };
		console.log(`${name} error: ${error.message}`);
	}
	save();
}
finishRun(0);
if (run.gitStatus) {
	run.exit = 1;
	save();
	console.log(`The clone is not clean:\n${run.gitStatus}`);
}
console.log(`Results: ${resultsFile}\nClean up with: rm -rf ${dir}`);
process.exit(run.exit);
