// What `npm run verify` records about a run, and the summary it prints. The record is written
// before the first check and again around each one, so an interrupted run reads as unfinished.
// verify.mjs picks the checks and runs them in order.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
	closeSync,
	lstatSync,
	mkdtempSync,
	openSync,
	readFileSync,
	readSync,
	renameSync,
	rmSync,
	statSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { CheckPlan, Selection, SuiteFiles } from './verify-routing.ts';

export interface Snapshot {
	/** One Git tree id for every file Git does not ignore, as it is on disk. */
	tree: string;
	/** The files in that tree, relative to the repository root. */
	files: string[];
}

export interface SuiteCounts {
	suite: string;
	status: string;
	discovered: number;
	executed: number;
	skipped: number;
	failed: number;
	durationMs: number;
}

export interface FailedTest {
	suite: string;
	/** The `e2e/` file name. */
	file: string;
	title: string;
}

export interface CheckRecord {
	check: string;
	status: 'pending' | 'running' | 'passed' | 'failed' | 'skipped';
	exitCode?: number | null;
	startedAt?: string;
	durationMs: number;
	/** The check's output, relative to the repository root. */
	log: string;
	/** A browser check's spec files by suite. */
	files?: SuiteFiles;
	e2e?: SuiteCounts[];
}

export interface Failure {
	check: string;
	log: string;
	rerun: string;
	/** The first failed browser test, when the report names one. */
	file?: string;
	title?: string;
}

export interface VerifyRecord {
	/** The commit checked out when the run started. */
	revision: string;
	dirty: boolean;
	base: string;
	/** `leftToCi`: checks this run would have made, and did not (`--leave-to-ci`). */
	selection: Selection & { changedPaths: string[]; checks: string[]; leftToCi?: string[] };
	startedAt: string;
	finishedAt: string | null;
	durationMs: number | null;
	/** `modules` is `installedModules`, `null` when it changed during the run. */
	versions: { node: string; modules?: string | null };
	workers: string | Record<string, number>;
	fingerprint: { start: string | null; end: string | null };
	/** Files written while the checks ran, even if their content ended up the same. */
	writtenDuringRun: string[];
	results: CheckRecord[];
	firstFailure: Failure | null;
	/** `out of date` when files changed during the run. Whether it still holds is `recordState`. */
	verdict: 'unfinished' | 'passed' | 'failed' | 'out of date';
}

/**
 * The tree of the working copy at `cwd`, built in a temporary index so the real one is left
 * alone. `null` when it cannot be trusted to show every change.
 */
export function snapshot(cwd: string): Snapshot | null {
	const temp = mkdtempSync(join(tmpdir(), 'wobble-index-'));
	const index = join(temp, 'index');
	const git = (dir: string, args: string[], env = process.env, input?: string) => {
		const run = spawnSync(
			'git',
			['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args],
			{ cwd: dir, env, input, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }
		);
		if (run.status !== 0) throw new Error(run.stderr);
		return run.stdout;
	};
	try {
		const root = git(cwd, ['rev-parse', '--show-toplevel']).trim();
		const env = { ...process.env, GIT_INDEX_FILE: index };
		// A fresh index holds no cached file stats and no assume-unchanged or skip-worktree marks,
		// so `git add` reads every file.
		git(root, ['read-tree', 'HEAD'], env);
		git(root, ['add', '-A'], env);
		// A file staged with `add -f` is tracked, though `add -A` passes over it as ignored.
		// Only those: `update-index` fails on a tracked file that has become a folder.
		const forced = git(root, ['ls-files', '-ci', '--exclude-standard', '-z']);
		git(root, ['update-index', '--add', '--remove', '-z', '--stdin'], env, forced);
		const tree = git(root, ['write-tree'], env).trim();
		const entries = git(root, ['ls-files', '-s', '-z'], env).split('\0').filter(Boolean);
		// A nested repository is one entry: edits inside it would not change the tree.
		if (entries.some((entry) => entry.startsWith('160000 '))) return null;
		return { tree, files: entries.map((entry) => entry.slice(entry.indexOf('\t') + 1)) };
	} catch {
		return null;
	} finally {
		rmSync(temp, { recursive: true, force: true });
	}
}

/**
 * The files written since `marker` was. An edit undone before the run ends leaves the start
 * and end trees alike, but the checks may have seen it.
 */
export function writtenSince(root: string, files: string[], marker: string): string[] {
	const since = statSync(marker).ctimeMs;
	return [...new Set(files)].filter((file) => {
		try {
			return lstatSync(join(root, file)).ctimeMs >= since;
		} catch {
			return false;
		}
	});
}

/** How a record reads now. `present` is the tree of the working copy at this moment. */
export function recordState(record: VerifyRecord, present: string | null): VerifyRecord['verdict'] {
	if (record.verdict === 'unfinished') return 'unfinished';
	const { start, end } = record.fingerprint;
	const current =
		start !== null && start === end && end === present && record.writtenDuringRun.length === 0;
	return current ? record.verdict : 'out of date';
}

/** What npm last installed: Git ignores `node_modules`, so no tree id covers it. */
export function installedModules(root: string): string | null {
	try {
		const lock = readFileSync(join(root, 'node_modules/.package-lock.json'));
		return createHash('sha256').update(lock).digest('hex');
	} catch {
		return null;
	}
}

/**
 * The record showing that what the pre-push hook would run passed on exactly `tree`, with the
 * same Node and packages. The newest run of those files decides, finished or not, so an older
 * pass cannot hide a later failure or interruption. A later Rust or browser failure does not
 * matter: the hook never runs those.
 */
export function pushProof(
	records: VerifyRecord[],
	tree: string,
	node: string,
	modules: string | null
): VerifyRecord | undefined {
	// By start time: file names begin with the commit, so they do not sort by age.
	const last = records
		.filter(({ fingerprint: { start, end } }) => start === tree || end === tree || start === null)
		.sort((a, b) => a.startedAt.localeCompare(b.startedAt))
		.at(-1);
	if (!last || modules === null) return;
	const state = recordState(last, tree);
	const proven =
		(state === 'passed' || state === 'failed') &&
		last.versions.node === node &&
		last.versions.modules === modules &&
		['lint', 'check', 'test'].every((name) =>
			last.results.some(({ check, status }) => check === name && status === 'passed')
		);
	return proven ? last : undefined;
}

/** Replace the record in one step, so a reader never meets half a file. */
export function writeRecord(path: string, record: VerifyRecord): void {
	writeFileSync(`${path}.tmp`, JSON.stringify(record, null, 2) + '\n');
	renameSync(`${path}.tmp`, path);
}

/**
 * Run one check with its output going straight to `log`, so saving it cannot change how the
 * check ends. With `echo`, the log is also copied to stdout as it grows.
 */
export function runCheck(
	check: CheckPlan,
	{ env, log, echo }: { env: NodeJS.ProcessEnv; log: string; echo: boolean }
): { child: ChildProcess; done: Promise<{ status: number | null; signal: string | null }> } {
	const output = openSync(log, 'a');
	const input = openSync(log, 'r');
	const buffer = Buffer.alloc(64 * 1024);
	const copy = () => {
		for (let read; (read = readSync(input, buffer, 0, buffer.length, null)) > 0;) {
			process.stdout.write(Buffer.from(buffer.subarray(0, read)));
		}
	};
	const timer = echo ? setInterval(copy, 100) : undefined;
	// Its own process group, so a signal can stop everything the check started.
	const child = spawn(check.command, check.args, {
		stdio: ['ignore', output, output],
		env,
		detached: true
	});
	const done = new Promise<{ status: number | null; signal: string | null }>((settle) => {
		const finish = (status: number | null, signal: string | null) => {
			clearInterval(timer);
			if (echo) copy();
			closeSync(input);
			closeSync(output);
			settle({ status, signal });
		};
		child.once('error', (error) => {
			writeFileSync(output, `${error.message}\n`);
			finish(null, null);
		});
		child.once('exit', finish);
	});
	return { child, done };
}

interface ReportSuite {
	title: string;
	specs?: { title: string; file: string; ok: boolean }[];
	suites?: ReportSuite[];
}

function firstFailed(
	suite: ReportSuite,
	titles: string[]
): { file: string; title: string } | undefined {
	const spec = suite.specs?.find((candidate) => !candidate.ok);
	if (spec) return { file: spec.file, title: [...titles, spec.title].join(' › ') };
	for (const child of suite.suites ?? []) {
		const found = firstFailed(child, [...titles, child.title]);
		if (found) return found;
	}
}

const readJson = (file: string) => {
	try {
		return JSON.parse(readFileSync(file, 'utf8'));
	} catch {
		return undefined;
	}
};

/** What a browser check's run directory (e2e-all.sh) says was found, run and failed first. */
export function browserResult(runDir: string): { suites?: SuiteCounts[]; failed?: FailedTest } {
	const manifest = readJson(join(runDir, 'manifest.json'));
	if (!manifest) return {};
	const suites: SuiteCounts[] = manifest.suites.map(
		({ suite, status, discovered, executed, skipped, failed, durationMs }: SuiteCounts) => ({
			suite,
			status,
			discovered,
			executed,
			skipped,
			failed,
			durationMs
		})
	);
	for (const { suite, status } of suites) {
		if (status === 'passed') continue;
		const report = readJson(join(runDir, suite, 'results.json'));
		// The top-level suites are the files; their titles are not part of a test's title.
		for (const file of (report?.suites ?? []) as ReportSuite[]) {
			const failed = firstFailed(file, []);
			if (failed) return { suites, failed: { suite, ...failed } };
		}
	}
	return { suites };
}

const quote = (value: string) => `'${value.replaceAll("'", `'\\''`)}'`;

/** The command that runs a failed check again: for a browser test, only its file. */
export function rerunCommand(check: CheckPlan, failed?: FailedTest): string {
	if (!check.name.startsWith('e2e:')) return [check.command, ...check.args].join(' ');
	const env = ['WOBBLE_E2E_GREP', 'WOBBLE_E2E_WEBKIT'].flatMap((name) => {
		const value = check.env[name] ?? process.env[name];
		return value ? [`${name}=${quote(value)}`] : [];
	});
	const files = failed
		? JSON.stringify({ [failed.suite]: [failed.file] })
		: check.env.WOBBLE_E2E_FILES;
	const suites = failed ? [failed.suite] : check.args;
	return [...env, `WOBBLE_E2E_FILES=${quote(files)}`, check.command, ...suites].join(' ');
}

const short = (id: string) => (/^[0-9a-f]{40,}$/.test(id) ? id.slice(0, 12) : id);
// eslint-disable-next-line no-control-regex
const oneLine = (text: string) => text.replace(/[\u0000-\u001f]+/g, ' ');

/**
 * At most 15 lines: names, paths and commands only, never a check's output, because CI job
 * pages are public.
 */
export const leftToCiLines = ({ selection }: VerifyRecord) =>
	selection.leftToCi?.length
		? [`NOT RUN here (the pull request's checks must pass them): ${selection.leftToCi.join(', ')}`]
		: [];

export function summaryLines(
	record: VerifyRecord,
	present: string | null,
	recordPath: string
): string[] {
	const state = recordState(record, present);
	const { start, end } = record.fingerprint;
	const why =
		state === 'out of date'
			? ` (the checks ${record.firstFailure ? 'failed' : 'passed'}, but the files changed)`
			: '';
	// In the headline, so that a run with checks left out cannot read as a whole one.
	const part = record.selection.leftToCi?.length ? ', PARTIAL: some checks are left to CI' : '';
	const lines = [`Verify: ${state}${why}${part}`];
	if (!start || (record.verdict !== 'unfinished' && !end)) {
		lines.push('Tree: could not be read, so this result cannot count as current');
	} else {
		lines.push(`Tree: ${short(start)}${end && end !== start ? ` -> ${short(end)}` : ''}`);
	}
	const written = record.writtenDuringRun;
	if (written.length > 0) {
		const more = written.length > 3 ? ` (and ${written.length - 3} more)` : '';
		lines.push(`Written during the run: ${written.slice(0, 3).join(', ')}${more}`);
	}
	lines.push(
		`Commit: ${short(record.revision)}, base ${short(record.base)}, ` +
			`${record.selection.changedPaths.length} changed path(s)`
	);
	const checks = record.results.map(({ check, status, durationMs }) =>
		status === 'passed' || status === 'failed'
			? `${check} ${status} in ${Math.round(durationMs / 1000)}s`
			: `${check} ${status}`
	);
	lines.push(`Checks: ${checks.join(', ') || 'none selected'}`);
	lines.push(...leftToCiLines(record));
	const browser = record.results.flatMap(({ check, e2e }) =>
		e2e
			? [
					`${check}: ` +
						e2e
							.map(({ suite, executed, discovered }) => `${suite} ${executed}/${discovered}`)
							.join(', ')
				]
			: []
	);
	if (browser.length > 0) lines.push(`Browser tests run/found: ${browser.join('; ')}`);
	const failure = record.firstFailure;
	if (failure) {
		lines.push(`First failure: ${failure.check}`);
		if (failure.file) lines.push(`  File: e2e/${failure.file}`);
		if (failure.title) lines.push(`  Test: ${oneLine(failure.title)}`);
		lines.push(`  Log: ${failure.log}`, `  Re-run: ${failure.rerun}`);
	}
	lines.push(`Record: ${recordPath}`);
	return lines;
}
