// What `npm run verify` records about a run, and the summary it prints. The record is written
// before the first check and again around each one, so an interrupted run reads as unfinished.
// verify.mjs picks the checks and runs them in order.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import {
	closeSync,
	copyFileSync,
	existsSync,
	lstatSync,
	mkdtempSync,
	openSync,
	readFileSync,
	readSync,
	renameSync,
	rmSync,
	statSync,
	utimesSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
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
	selection: Selection & { changedPaths: string[]; checks: string[] };
	startedAt: string;
	finishedAt: string | null;
	durationMs: number | null;
	versions: { node: string };
	workers: string | Record<string, number>;
	fingerprint: { start: string | null; end: string | null };
	/** Files written while the checks ran, even if their content ended up the same. */
	writtenDuringRun: string[];
	results: CheckRecord[];
	firstFailure: Failure | null;
	/** What the checks said. Whether that still holds is `recordState`. */
	verdict: 'unfinished' | 'passed' | 'failed';
}

/**
 * The tree of the working copy at `cwd`, built in a temporary copy of the index so the real one
 * is left alone. `null` when it cannot be trusted to show every change.
 */
export function snapshot(cwd: string): Snapshot | null {
	const temp = mkdtempSync(join(tmpdir(), 'wobble-index-'));
	const index = join(temp, 'index');
	const git = (dir: string, args: string[], env: NodeJS.ProcessEnv = process.env) => {
		const run = spawnSync(
			'git',
			['-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args],
			{ cwd: dir, env, encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 }
		);
		if (run.status !== 0) throw new Error(run.stderr);
		return run.stdout;
	};
	try {
		const root = git(cwd, ['rev-parse', '--show-toplevel']).trim();
		const source = resolve(root, git(root, ['rev-parse', '--git-path', 'index']).trim());
		const env = { ...process.env, GIT_INDEX_FILE: index };
		// Git trusts its cached file stats for files older than the index. A very old index makes
		// it read every file, so a same-size edit with the same time stamp is still seen.
		const age = () => utimesSync(index, 1, 1);
		if (existsSync(source)) {
			copyFileSync(source, index);
			age();
		}
		// `git add` passes over files marked assume-unchanged or skip-worktree.
		const marked = git(root, ['ls-files', '-v', '-z'], env)
			.split('\0')
			.filter((line) => /^[a-zS] /.test(line))
			.map((line) => line.slice(2));
		if (marked.length > 0) {
			git(root, ['update-index', '--no-assume-unchanged', '--', ...marked], env);
			git(root, ['update-index', '--no-skip-worktree', '--', ...marked], env);
			age();
		}
		git(root, ['add', '-A'], env);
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
export function recordState(
	record: VerifyRecord,
	present: string | null
): 'unfinished' | 'out of date' | 'passed' | 'failed' {
	if (record.verdict === 'unfinished') return 'unfinished';
	const { start, end } = record.fingerprint;
	const current =
		start !== null && start === end && end === present && record.writtenDuringRun.length === 0;
	return current ? record.verdict : 'out of date';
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
	const child = spawn(check.command, check.args, { stdio: ['inherit', output, output], env });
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
export function summaryLines(
	record: VerifyRecord,
	present: string | null,
	recordPath: string
): string[] {
	const state = recordState(record, present);
	const { start, end } = record.fingerprint;
	const why =
		state === 'out of date'
			? ` (the checks ${record.verdict}, but the result does not match the files)`
			: '';
	const lines = [`Verify: ${state}${why}`];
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
