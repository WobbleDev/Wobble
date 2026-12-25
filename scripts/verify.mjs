#!/usr/bin/env node
// `npm run verify`: run the checks a change needs before it is called done.
// lint, check and test always run, sequentially; test:rust and the affected Playwright
// areas are added from the changed paths (rules: scripts/verify-routing.ts). Keeps a record of
// the run and each check's log under test-results/verify/ (scripts/verify-record.ts).
// Needs a Node that strips TypeScript types (22.18+ or 24).
// The base is where HEAD leaves `origin/main` (scripts/main-base.ts), so committed work counts.
// Without a common commit it stops before any check; `--base <ref>` overrides it.
// `--e2e-only` drops lint, check, test and test:rust from the plan (CI runs those in their own
// jobs) and keeps only the selected Playwright runs.
// `--full` (with `--e2e-only`) takes the full merge set instead of the affected areas, and
// `--part 1|2|3` keeps one CI job's share of the browser runs (verify-routing.ts).
// `--parts` only prints, as JSON, which shares have anything to run.
// `--leave-to-ci` runs lint, check and test only, for a change that goes into a pull request: the
// Rust and browser tests it would have run are named, and CI's required jobs run them there.
// `--quiet` sends check output only to the logs; `--summary <file>` also appends the closing
// summary to that file (CI's job page).
// Usage: npm run verify [-- --base <ref>] [--dry-run] [--e2e-only [--full] [--part <n>]] [--parts]
//        [--leave-to-ci] [--quiet] [--out <file>]
import { spawnSync } from 'node:child_process';
import {
	appendFileSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { createServer } from 'node:net';
import { join, relative, resolve } from 'node:path';
import { mainBase, mainRef } from './main-base.ts';
import {
	browserResult,
	installedModules,
	recordState,
	rerunCommand,
	runCheck,
	snapshot,
	summaryLines,
	writeRecord,
	writtenSince
} from './verify-record.ts';
import {
	browserParts,
	ciRunsIt,
	fullSelection,
	hasSmokeTag,
	planChecks,
	routeChanges,
	selectionPart
} from './verify-routing.ts';

const args = process.argv.slice(2);
// `--name value` or `--name=value`; `undefined` when it is not given at all.
const option = (name) => {
	const index = args.findIndex((arg) => arg === name || arg.startsWith(`${name}=`));
	if (index === -1) return undefined;
	const value = args[index] === name ? args[index + 1] : args[index].slice(name.length + 1);
	// Falling back to the default would compare with something else than was asked for, and the
	// next option taken as a value could name no changes at all.
	if (!value || value.startsWith('--')) {
		console.error(`${name} needs a value. No checks ran.`);
		process.exit(1);
	}
	return value;
};
// Read before anything runs, so a missing value stops the run at once.
const [baseOption, outOption, summaryFile, partOption] = [
	'--base',
	'--out',
	'--summary',
	'--part'
].map(option);
const listParts = args.includes('--parts');
const dryRun = listParts || args.includes('--dry-run');
const e2eOnly = listParts || args.includes('--e2e-only');
const full = args.includes('--full');
const leaveToCi = args.includes('--leave-to-ci');
const part = browserParts.find((n) => String(n) === partOption);
if (partOption !== undefined && !part) {
	console.error(`--part takes one of ${browserParts.join(', ')}. No checks ran.`);
	process.exit(1);
}
// Either one would drop checks from a run that reads as a whole verification.
if ((full || part) && !e2eOnly) {
	console.error('--full and --part need --e2e-only. No checks ran.');
	process.exit(1);
}
// CI passes `--e2e-only`: leaving the browser tests to CI there would run nothing at all.
if (leaveToCi && e2eOnly) {
	console.error('--leave-to-ci does not go with --e2e-only or --parts. No checks ran.');
	process.exit(1);
}
const quiet = args.includes('--quiet');
// Machine-wide heavy lock (same protocol as scripts/heavy-lock.sh); nested e2e-all.sh skips it.
const heavyLock = join(process.env.TMPDIR || tmpdir(), 'wobble-heavy.lock');
const alive = (pid) => {
	try {
		return (process.kill(pid, 0), true);
	} catch (error) {
		return error.code === 'EPERM';
	}
};
/** 0 when the lock names nobody. It can be let go at any moment, so only reading it tells. */
const lockHolder = () => {
	try {
		return Number(readFileSync(join(heavyLock, 'pid'), 'utf8'));
	} catch {
		return 0;
	}
};
// Taken before the changed paths are read, so a wait cannot leave the selection behind the files.
for (let waited = false; !dryRun;) {
	try {
		mkdirSync(heavyLock);
		break;
	} catch (error) {
		if (error.code !== 'EEXIST') throw error;
	}
	const pid = lockHolder();
	if (pid && !alive(pid)) {
		rmSync(heavyLock, { recursive: true, force: true });
		continue;
	}
	if (!waited) console.log(`waiting for heavy lock held by ${pid || 'unknown'}`);
	waited = true;
	await new Promise((done) => setTimeout(done, Number(process.env.WOBBLE_HEAVY_POLL ?? 10) * 1000));
}
if (!dryRun) {
	writeFileSync(join(heavyLock, 'pid'), String(process.pid));
	process.env.WOBBLE_HEAVY_LOCK_HELD = '1';
	process.on('exit', () => rmSync(heavyLock, { recursive: true, force: true }));
}
// A signal interrupts everything the running check started and leaves the record unfinished; a
// second one kills it all and exits at once. The check gets SIGINT whichever signal came:
// Playwright stops its web server on that one, and leaves it running on SIGTERM.
const signals = ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT'];
let running;
let interrupted = false;
const stop = (signal) => {
	try {
		process.kill(-running.pid, signal);
	} catch {
		// Nothing of it is left.
	}
};
for (const signal of signals) {
	process.on(signal, () => {
		if (!running) process.exit(130);
		if (interrupted) {
			stop('SIGKILL');
			process.exit(130);
		}
		interrupted = true;
		stop('SIGINT');
	});
}

const base = baseOption ?? mainBase();
if (!base) {
	console.error(
		`No common commit with ${mainRef}, so committed work cannot be told apart. No checks ran.\n` +
			// The full refspec: a single-branch clone would not create origin/main from `main`.
			'Fetch it (`git fetch origin main:refs/remotes/origin/main`, adding `--unshallow` ' +
			'in a shallow clone), ' +
			'or name the commit to compare with: `npm run verify -- --base <ref>`.'
	);
	process.exit(1);
}

const startedAt = new Date();
const stamp = startedAt.toISOString().replace(/[:.]/g, '-');
const evidenceDir = resolve('test-results', 'verify');
const runDir = join(evidenceDir, `run-${stamp}`);
const checkDir = (check) => join(runDir, check.name.replace(/:/g, '-'));
const marker = join(runDir, 'started');
let start = null;
if (!dryRun) {
	mkdirSync(runDir, { recursive: true });
	writeFileSync(marker, '');
	start = snapshot('.');
}

// A failed command must not read as "nothing changed": that would pass without the checks.
const git = (...gitArgs) => {
	const run = spawnSync('git', gitArgs, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
	if (run.status !== 0) {
		console.error(`git ${gitArgs.join(' ')} failed. No checks ran.\n${run.stderr ?? run.error}`);
		process.exit(1);
	}
	return run.stdout.split('\n').filter(Boolean);
};
// Everything that differs from the base in the working tree, staged or not, plus new files.
const changed = [
	...new Set([
		// `--`: a mistyped base that happens to name a file or folder is an error, not a filter.
		// `--no-renames`: a moved file counts under its old path too, so the area it left is checked.
		...git('diff', '--name-only', '--no-renames', base, '--'),
		...git('ls-files', '--others', '--exclude-standard')
	])
].sort();

const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'));
const specFiles = readdirSync('e2e').filter((file) => file.endsWith('.spec.ts'));
const config = {
	specFiles,
	smokeSpecs: specFiles.filter((file) => hasSmokeTag(readFileSync(join('e2e', file), 'utf8'))),
	areas: readJson('e2e/areas.json'),
	suites: readJson('e2e/suites.json'),
	uiSpecs: (await import('../e2e/ui-specs.ts')).uiSpecs
};
// Balances the two halves of `regular`; tests made in a loop count once, which is close enough.
const testCount = (file) =>
	readFileSync(join('e2e', file), 'utf8').match(/^\s*test\(/gm)?.length ?? 1;
const routed = routeChanges(changed, config);
const whole = full ? fullSelection(routed, config) : routed;
const selection = part ? selectionPart(whole, part, config, testCount) : whole;

if (listParts) {
	const busy = browserParts.filter((n) => {
		const share = selectionPart(whole, n, config, testCount);
		return planChecks(share, '0').some((check) => check.name.startsWith('e2e:'));
	});
	console.log(JSON.stringify(busy));
	process.exit(0);
}

const freePort = () =>
	new Promise((resolvePort) => {
		const server = createServer();
		server.listen(0, '127.0.0.1', () => {
			const { port } = server.address();
			server.close(() => resolvePort(String(port)));
		});
	});

const revision = git('rev-parse', 'HEAD')[0];
const fullPlan = planChecks(selection, await freePort());
const plan = e2eOnly
	? fullPlan.filter((check) => check.name.startsWith('e2e:'))
	: fullPlan.filter((check) => !(leaveToCi && ciRunsIt(check)));
const leftToCi = leaveToCi ? fullPlan.filter(ciRunsIt).map((check) => check.name) : [];
const out = outOption ?? join(evidenceDir, `verify-${revision.slice(0, 8)}-${stamp}.json`);

if (dryRun || !quiet) {
	console.log(`Base ${base}; ${changed.length} changed path(s).`);
	for (const reason of selection.reasons) console.log(`  broadens: ${reason}`);
	console.log(`Checks: ${plan.map((check) => check.name).join(' -> ')}`);
	if (leftToCi.length > 0) console.log(`Left to CI: ${leftToCi.join(', ')}`);
}
if (dryRun) process.exit(0);

const local = (path) => relative(process.cwd(), path);
const record = {
	revision,
	dirty: git('status', '--porcelain').length > 0,
	base,
	selection: {
		...selection,
		changedPaths: changed,
		checks: plan.map((check) => check.name),
		leftToCi
	},
	startedAt: startedAt.toISOString(),
	finishedAt: null,
	durationMs: null,
	versions: { node: process.version, modules: installedModules('.') },
	// Playwright workers per suite (playwright.config.ts), unless WOBBLE_E2E_WORKERS overrides.
	workers: process.env.WOBBLE_E2E_WORKERS ?? { regular: 2, ui: 3, isolated: 1 },
	fingerprint: { start: start?.tree ?? null, end: null },
	writtenDuringRun: [],
	results: plan.map((check) => ({
		check: check.name,
		status: 'pending',
		durationMs: 0,
		log: local(`${checkDir(check)}.log`),
		...(check.env.WOBBLE_E2E_FILES ? { files: JSON.parse(check.env.WOBBLE_E2E_FILES) } : {})
	})),
	firstFailure: null,
	verdict: 'unfinished'
};
mkdirSync(resolve(out, '..'), { recursive: true });
const save = () => writeRecord(out, record);
save();

// A reader that goes away (`| head`) must not end the run.
process.stdout.on('error', () => {});
for (const [index, check] of plan.entries()) {
	const entry = record.results[index];
	if (record.firstFailure) {
		entry.status = 'skipped';
		continue;
	}
	if (!quiet) console.log(`== ${check.name}`);
	const started = Date.now();
	entry.status = 'running';
	entry.startedAt = new Date(started).toISOString();
	save();
	const { child, done } = runCheck(check, {
		log: entry.log,
		echo: !quiet,
		env: {
			...process.env,
			...check.env,
			...(check.name.startsWith('e2e:') ? { WOBBLE_E2E_RUN_DIR: checkDir(check) } : {})
		}
	});
	running = child;
	const run = await done;
	interrupted ||= signals.includes(run.signal) || [130, 143].includes(run.status);
	// Before the lock goes: a process that ignored the signal may have outlived the check.
	if (interrupted) stop('SIGKILL');
	running = undefined;
	if (interrupted) break;
	entry.status = run.status === 0 ? 'passed' : 'failed';
	entry.exitCode = run.status;
	entry.durationMs = Date.now() - started;
	const browser = check.name.startsWith('e2e:') ? browserResult(checkDir(check)) : {};
	if (browser.suites) entry.e2e = browser.suites;
	if (entry.status === 'failed') {
		record.firstFailure = {
			check: check.name,
			log: entry.log,
			rerun: rerunCommand(check, browser.failed),
			...(browser.failed ? { file: browser.failed.file, title: browser.failed.title } : {})
		};
	}
	save();
	if (!quiet) {
		console.log(`== ${check.name} ${entry.status} in ${Math.round(entry.durationMs / 1000)}s`);
	}
}

let present = null;
if (!interrupted) {
	const end = snapshot('.');
	present = end?.tree ?? null;
	const finishedAt = new Date();
	record.finishedAt = finishedAt.toISOString();
	record.durationMs = finishedAt - startedAt;
	record.fingerprint.end = present;
	if (installedModules('.') !== record.versions.modules) record.versions.modules = null;
	record.writtenDuringRun = writtenSince(
		'.',
		[...(start?.files ?? []), ...(end?.files ?? [])],
		marker
	);
	record.verdict = record.results.every((entry) => entry.status === 'passed') ? 'passed' : 'failed';
	record.verdict = recordState(record, present);
}
save();

const summary = summaryLines(record, present, local(out)).join('\n');
console.log(summary);
if (summaryFile) appendFileSync(summaryFile, `### Verify\n\n\`\`\`text\n${summary}\n\`\`\`\n`);
// Not `process.exit`: output still on its way to a pipe would be cut off.
process.exitCode = interrupted ? 130 : record.verdict === 'passed' ? 0 : 1;
