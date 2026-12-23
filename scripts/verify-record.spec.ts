// The verification record: the tree id that dates it, the states it can be read in, and whole
// runs of verify.mjs against a throwaway repository with stand-in checks.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import {
	chmodSync,
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	renameSync,
	rmSync,
	utimesSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import {
	pushProof,
	recordState,
	snapshot,
	summaryLines,
	type VerifyRecord
} from './verify-record.ts';

const verify = resolve('scripts/verify.mjs');
const temps: string[] = [];
const running: ChildProcess[] = [];

// A git hook exports GIT_DIR and friends, which would aim every command at this repository.
beforeAll(() => {
	for (const name of Object.keys(process.env)) {
		if (name.startsWith('GIT_')) vi.stubEnv(name, undefined);
	}
});
afterEach(() => {
	for (const child of running.splice(0)) {
		try {
			// The group: a check still holding must not outlive its test.
			process.kill(-child.pid!, 'SIGKILL');
		} catch {
			// Already gone.
		}
	}
});
afterAll(() => {
	// A test that failed early may have left a held check behind.
	for (const pid of temps.flatMap(held).filter(alive)) process.kill(pid, 'SIGKILL');
	vi.unstubAllEnvs();
	for (const temp of temps) rmSync(temp, { recursive: true, force: true });
});

const temporary = () => {
	const dir = mkdtempSync(join(tmpdir(), 'wobble-verify-spec-'));
	temps.push(dir);
	return dir;
};

const git = (root: string, ...args: string[]) => {
	const identity = ['-c', 'user.name=Test', '-c', 'user.email=test@example.test'];
	const run = spawnSync('git', [...identity, ...args], { cwd: root, encoding: 'utf8' });
	expect(run.status, run.stderr).toBe(0);
	return run.stdout;
};

const write = (root: string, file: string, content: string) => {
	mkdirSync(dirname(join(root, file)), { recursive: true });
	writeFileSync(join(root, file), content);
};

/** A committed repository holding `files`. */
function repository(files: Record<string, string> = {}) {
	const root = temporary();
	git(root, 'init', '--quiet');
	const all = { '.gitignore': 'ignored/\ntest-results/\n', 'tracked.txt': 'one\n', ...files };
	for (const [file, content] of Object.entries(all)) write(root, file, content);
	git(root, 'add', '-A');
	git(root, 'commit', '--quiet', '-m', 'start');
	git(root, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
	return root;
}

const tree = (root: string) => snapshot(root)?.tree;
const pause = () => new Promise((done) => setTimeout(done, 50));

describe('the fingerprint', { timeout: 30_000 }, () => {
	it('changes when a tracked file is edited or a file is added', () => {
		const root = repository();
		const before = tree(root);
		expect(before).toMatch(/^[0-9a-f]{40}$/);

		write(root, 'tracked.txt', 'two\n');
		const edited = tree(root);
		expect(edited).not.toBe(before);

		write(root, 'added.txt', 'new\n');
		expect(tree(root)).not.toBe(edited);
	});

	it('stays when the same content is committed or an ignored file changes', () => {
		const root = repository();
		write(root, 'tracked.txt', 'two\n');
		write(root, 'added.txt', 'new\n');
		const before = tree(root);

		write(root, 'ignored/output.log', 'noise\n');
		expect(tree(root)).toBe(before);

		git(root, 'add', '-A');
		git(root, 'commit', '--quiet', '-m', 'same content');
		expect(tree(root)).toBe(before);
	});

	it('covers an ignored file that was staged anyway', () => {
		const root = repository();
		write(root, 'ignored/kept.txt', 'one\n');
		git(root, 'add', '-f', 'ignored/kept.txt');
		const before = tree(root);
		write(root, 'ignored/kept.txt', 'two\n');
		expect(tree(root)).not.toBe(before);
	});

	it('is still given when a tracked file has become a folder', () => {
		const root = repository();
		rmSync(join(root, 'tracked.txt'));
		write(root, 'tracked.txt/inner.txt', 'one\n');
		const before = tree(root);
		expect(before).toMatch(/^[0-9a-f]{40}$/);
		write(root, 'tracked.txt/inner.txt', 'two\n');
		expect(tree(root)).not.toBe(before);
	});

	it('leaves the real index alone', () => {
		const root = repository();
		write(root, 'added.txt', 'new\n');
		const status = git(root, 'status', '--porcelain');
		tree(root);
		expect(git(root, 'status', '--porcelain')).toBe(status);
	});

	it('sees an edit that keeps the size and time stamp', () => {
		const root = repository();
		git(root, 'config', 'core.trustctime', 'false');
		git(root, 'config', 'core.checkStat', 'minimal');
		const stamp = new Date('2001-02-03T04:05:06Z');
		utimesSync(join(root, 'tracked.txt'), stamp, stamp);
		git(root, 'update-index', '--refresh');
		const before = tree(root);

		write(root, 'tracked.txt', 'two\n');
		utimesSync(join(root, 'tracked.txt'), stamp, stamp);
		expect(git(root, 'status', '--porcelain')).toBe('');
		expect(tree(root)).not.toBe(before);
	});

	it.each(['--assume-unchanged', '--skip-worktree'])('sees an edit to a file marked %s', (mark) => {
		const root = repository();
		git(root, 'update-index', mark, 'tracked.txt');
		const before = tree(root);
		write(root, 'tracked.txt', 'changed\n');
		expect(tree(root)).not.toBe(before);
	});

	it('is not given where edits could hide in a nested repository', () => {
		const root = repository();
		git(root, 'init', '--quiet', 'nested');
		git(join(root, 'nested'), 'commit', '--quiet', '--allow-empty', '-m', 'nested');
		expect(snapshot(root)).toBeNull();
	});
});

const record = (changes: Partial<VerifyRecord> = {}): VerifyRecord => ({
	revision: 'a'.repeat(40),
	dirty: false,
	base: 'main',
	selection: {
		rust: false,
		areas: [],
		isolatedSuites: [],
		ui: false,
		smoke: false,
		files: {},
		smokeFiles: {},
		reasons: [],
		changedPaths: [],
		checks: []
	},
	startedAt: '2026-01-01T00:00:00.000Z',
	finishedAt: '2026-01-01T00:01:00.000Z',
	durationMs: 60_000,
	versions: { node: 'v22' },
	workers: '1',
	fingerprint: { start: 'tree', end: 'tree' },
	writtenDuringRun: [],
	results: [],
	firstFailure: null,
	verdict: 'passed',
	...changes
});

describe('how a record reads', () => {
	it('is current only while both fingerprints equal the present one', () => {
		expect(recordState(record(), 'tree')).toBe('passed');
		expect(recordState(record({ verdict: 'failed' }), 'tree')).toBe('failed');
		expect(recordState(record(), 'later')).toBe('out of date');
		expect(recordState(record(), null)).toBe('out of date');
		for (const fingerprint of [
			{ start: 'other', end: 'tree' },
			{ start: null, end: null }
		]) {
			expect(recordState(record({ fingerprint }), fingerprint.end)).toBe('out of date');
		}
		expect(recordState(record({ writtenDuringRun: ['a.txt'] }), 'tree')).toBe('out of date');
	});

	it('is never passed while unfinished', () => {
		expect(recordState(record({ verdict: 'unfinished' }), 'tree')).toBe('unfinished');
	});

	it('fits 15 lines with everything there is to say', () => {
		const lines = summaryLines(
			record({
				verdict: 'failed',
				fingerprint: { start: 'b'.repeat(40), end: 'c'.repeat(40) },
				writtenDuringRun: ['a', 'b', 'c', 'd', 'e'],
				results: ['lint', 'check', 'test', 'test:rust', 'e2e:smoke', 'e2e:workers'].map(
					(check) => ({
						check,
						status: 'passed' as const,
						durationMs: 1000,
						log: `${check}.log`,
						e2e: []
					})
				),
				firstFailure: {
					check: 'e2e:workers',
					log: 'e2e-workers.log',
					rerun: 'rerun',
					file: 'workers.spec.ts',
					title: 'first line\nsecond line'
				}
			}),
			'tree',
			'record.json'
		);
		expect(lines.length).toBeLessThanOrEqual(15);
		expect(lines.join('\n').split('\n')).toHaveLength(lines.length);
		expect(lines).toContain('Written during the run: a, b, c (and 2 more)');
	});
});

describe('what proves a push', () => {
	const passed = () =>
		record({
			versions: { node: 'v22', modules: 'installed' },
			results: ['lint', 'check', 'test'].map((check) => ({
				check,
				status: 'passed' as const,
				durationMs: 1,
				log: `${check}.log`
			}))
		});

	it('is a passing run, until a newer one that may be of the same files', () => {
		const proof = (...records: VerifyRecord[]) =>
			pushProof(records, 'tree', 'v22', 'installed') !== undefined;
		expect(proof(passed())).toBe(true);
		for (const fingerprint of [
			// Its files could not be read, or changed into these while it ran.
			{ start: null, end: null },
			{ start: 'other', end: 'tree' }
		]) {
			const newer = record({ startedAt: '2026-01-02T00:00:00.000Z', fingerprint });
			expect(proof(passed(), newer)).toBe(false);
		}
		// Passed, but on files that were not these when it began.
		const changed = { ...passed(), fingerprint: { start: 'other', end: 'tree' } };
		expect(proof(changed)).toBe(false);
		const elsewhere = record({
			startedAt: '2026-01-02T00:00:00.000Z',
			fingerprint: { start: 'other', end: 'other' }
		});
		expect(proof(passed(), elsewhere)).toBe(true);
	});

	it('is never a record without the packages it ran with', () => {
		const older = passed();
		older.versions = { node: 'v22' };
		expect(pushProof([older], 'tree', 'v22', 'installed')).toBeUndefined();
		older.versions.modules = null;
		expect(pushProof([older], 'tree', 'v22', null)).toBeUndefined();
	});
});

// Each stand-in check prints a line, then does what the environment asks of it by name.
const checkScript = `
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
const name = process.argv[2];
console.log('output of ' + name);
console.error('errors of ' + name);
if (process.env.HOLD === name) {
	// A child of the check's own, which shrugs off the gentler signals.
	const stubborn = "for (const s of ['SIGINT', 'SIGTERM']) process.on(s, () => {}); setInterval(() => {}, 1000);";
	const child = spawn(process.execPath, ['-e', stubborn], { stdio: 'ignore' });
	child.unref();
	mkdirSync('ignored', { recursive: true });
	writeFileSync('ignored/pids', process.pid + ' ' + child.pid);
	console.log('holding ' + name);
	while (!existsSync('ignored/go')) await new Promise((done) => setTimeout(done, 20));
	child.kill('SIGKILL');
}
if (process.env.REWRITE === name) writeFileSync('tracked.txt', readFileSync('tracked.txt'));
if (process.env.ADD === name) writeFileSync('added.txt', 'new');
if (process.env.FAIL === name) process.exit(3);
`;

/** Stands in for e2e-all.sh: writes what it writes, with one failed test. */
const browserScript = `#!/usr/bin/env node
const fs = require('node:fs');
const dir = process.env.WOBBLE_E2E_RUN_DIR;
const suites = process.argv.slice(2).map((suite) => ({
	suite, status: 'failed', discovered: 3, executed: 2, skipped: 1, failed: 1, durationMs: 5
}));
const report = { suites: [{ title: 'x.spec.ts', specs: [], suites: [{ title: 'a group', specs: [
	{ title: 'passes', file: 'x.spec.ts', ok: true },
	{ title: 'breaks', file: 'x.spec.ts', ok: false, attachments: [{ path: 'trace.zip' }] }
] }] }] };
for (const { suite } of suites) {
	fs.mkdirSync(dir + '/' + suite, { recursive: true });
	fs.writeFileSync(dir + '/' + suite + '/results.json', JSON.stringify(report));
}
fs.writeFileSync(dir + '/manifest.json', JSON.stringify({ suites }));
console.log('secret page text');
process.exit(1);
`;

function project() {
	const scripts = Object.fromEntries(
		['lint', 'check', 'test'].map((name) => [name, `node check.mjs ${name}`])
	);
	const root = repository({
		'package.json': JSON.stringify({ scripts }),
		'check.mjs': checkScript,
		'scripts/e2e-all.sh': browserScript,
		'e2e/areas.json': JSON.stringify({ workers: ['*.spec.ts'] }),
		'e2e/suites.json': JSON.stringify({ isolated: [], mapping: [] }),
		'e2e/x.spec.ts': ''
	});
	chmodSync(join(root, 'scripts/e2e-all.sh'), 0o755);
	return root;
}

// A process nothing has reaped yet (state Z) has stopped.
const alive = (pid: number) =>
	/^[^Z]/.test(spawnSync('ps', ['-o', 'stat=', '-p', String(pid)], { encoding: 'utf8' }).stdout);

/** The held check and its child, which are in a group of their own. */
const held = (root: string) =>
	existsSync(join(root, 'ignored/pids'))
		? readFileSync(join(root, 'ignored/pids'), 'utf8').split(' ').map(Number)
		: [];

/** Start verify in `root`, with a lock of its own and none of the caller's settings. */
function start(root: string, args: string[] = [], env: Record<string, string> = {}, lock?: string) {
	const inherited = Object.entries(process.env).filter(
		([name]) => !/^(GIT_|WOBBLE_|npm_|CI$|GITHUB_)/.test(name)
	);
	const child = spawn(process.execPath, [verify, ...args], {
		cwd: root,
		env: {
			...Object.fromEntries(inherited),
			TMPDIR: lock ?? temporary(),
			WOBBLE_HEAVY_POLL: '0.05',
			...env
		} as NodeJS.ProcessEnv,
		detached: true
	});
	running.push(child);
	let stdout = '';
	child.stdout.on('data', (data) => (stdout += data));
	let stderr = '';
	child.stderr.on('data', (data) => (stderr += data));
	const done = new Promise<number | null>((settle) => child.once('close', settle));
	return { child, done, output: () => stdout, errors: () => stderr };
}

async function run(root: string, args: string[] = [], env: Record<string, string> = {}) {
	const started = start(root, args, env);
	const code = await started.done;
	return { code, lines: started.output().trimEnd().split('\n'), record: readRecord(root) };
}

function readRecord(root: string): VerifyRecord {
	const dir = join(root, 'test-results/verify');
	const [file, ...others] = readdirSync(dir).filter((name) => name.endsWith('.json'));
	expect(others).toEqual([]);
	return JSON.parse(readFileSync(join(dir, file), 'utf8'));
}

describe('e2e-all.sh', { timeout: 60_000 }, () => {
	it('ends on a signal instead of going on to the next suite', async () => {
		// Stand-ins on PATH: the build does nothing, and each Playwright run waits to be stopped.
		const bin = temporary();
		const calls = join(bin, 'calls');
		write(bin, 'npm', '#!/bin/sh\n');
		write(bin, 'npx', `#!/bin/sh\necho run >>'${calls}'\nexec sleep 30\n`);
		for (const name of ['npm', 'npx']) chmodSync(join(bin, name), 0o755);
		const child = spawn(resolve('scripts/e2e-all.sh'), ['ui', 'ui'], {
			env: {
				...process.env,
				PATH: `${bin}:${process.env.PATH}`,
				TMPDIR: bin,
				WOBBLE_E2E_RUN_DIR: join(bin, 'run'),
				// The script only checks that nothing listens here.
				WOBBLE_E2E_PORT: '1',
				WOBBLE_HEAVY_LOCK_HELD: '1'
			},
			stdio: 'ignore',
			detached: true
		});
		running.push(child);
		const done = new Promise<number | null>((settle) => child.once('close', settle));
		await vi.waitFor(() => expect(existsSync(calls)).toBe(true), { timeout: 20_000 });
		process.kill(-child.pid!, 'SIGINT');

		expect(await done).toBe(130);
		expect(readFileSync(calls, 'utf8')).toBe('run\n');
	});
});

describe('a run', { timeout: 60_000 }, () => {
	it('prints one short summary when quiet, and keeps the output in logs', async () => {
		const root = project();
		const { code, lines, record } = await run(root, ['--quiet']);

		expect(code).toBe(0);
		expect(lines[0]).toBe('Verify: passed');
		expect(lines.length).toBeLessThanOrEqual(15);
		expect(lines.join('\n')).not.toContain('output of');
		expect(record).toMatchObject({ verdict: 'passed', firstFailure: null, writtenDuringRun: [] });
		expect(record.fingerprint.end).toBe(record.fingerprint.start);
		expect(recordState(record, tree(root)!)).toBe('passed');
		for (const { check, log, status } of record.results) {
			expect(status).toBe('passed');
			const saved = readFileSync(join(root, log), 'utf8');
			expect(saved).toContain(`output of ${check}`);
			expect(saved).toContain(`errors of ${check}`);
		}

		write(root, 'tracked.txt', 'later\n');
		expect(recordState(record, tree(root)!)).toBe('out of date');
	});

	it('records the first failure, how to run it again, and exits 1', async () => {
		const { code, lines, record } = await run(project(), ['--quiet'], { FAIL: 'check' });

		expect(code).toBe(1);
		expect(lines[0]).toBe('Verify: failed');
		expect(lines.length).toBeLessThanOrEqual(15);
		expect(record.results.map(({ status }) => status)).toEqual(['passed', 'failed', 'skipped']);
		expect(record.results[1].exitCode).not.toBe(0);
		expect(record.firstFailure).toMatchObject({ check: 'check', rerun: 'npm run check' });
		expect(lines).toContain(`  Log: ${record.firstFailure!.log}`);
	});

	it('shows output while the check is still running', async () => {
		const root = project();
		const { done, output } = start(root, [], { HOLD: 'lint' });
		await vi.waitFor(() => expect(output()).toContain('errors of lint'), { timeout: 20_000 });

		const midway = readRecord(root);
		expect(midway.verdict).toBe('unfinished');
		expect(midway.results.map(({ status }) => status)).toEqual(['running', 'pending', 'pending']);

		write(root, 'ignored/go', '');
		expect(await done).toBe(0);
		expect(output()).toContain('== lint passed');
		expect(output()).toContain('Verify: passed');
	});

	// A terminal signals verify's whole group; a timeout may signal only verify.
	it.each([
		['SIGINT', 'group'],
		['SIGINT', 'verify alone'],
		['SIGTERM', 'verify alone']
	] as const)('stops the checks and reads as unfinished after %s to %s', async (signal, target) => {
		const root = project();
		const { child, done, output } = start(root, [], { HOLD: 'check' });
		await vi.waitFor(() => expect(output()).toContain('holding check'), { timeout: 20_000 });
		process.kill(target === 'group' ? -child.pid! : child.pid!, signal);

		expect(await done).toBe(130);
		await vi.waitFor(() => expect(held(root).filter(alive)).toEqual([]));
		const record = readRecord(root);
		expect(record.verdict).toBe('unfinished');
		expect(record.results.map(({ status }) => status)).toEqual(['passed', 'running', 'pending']);
		expect(recordState(record, tree(root)!)).toBe('unfinished');
		expect(output()).not.toContain('Verify: passed');
	});

	it('reads as unfinished when killed outright', async () => {
		const root = project();
		const { child, done, output } = start(root, [], { HOLD: 'check' });
		await vi.waitFor(() => expect(output()).toContain('holding check'), { timeout: 20_000 });
		child.kill('SIGKILL');
		await done;
		// Nothing could pass the signal on.
		for (const pid of held(root).filter(alive)) process.kill(pid, 'SIGKILL');

		const record = readRecord(root);
		expect(record.verdict).toBe('unfinished');
		expect(recordState(record, tree(root)!)).toBe('unfinished');
	});

	it.each([
		['added', { ADD: 'check' }, 'added.txt'],
		['written and put back', { REWRITE: 'check' }, 'tracked.txt']
	])('fails as out of date when a file is %s during it', async (_, env, file) => {
		const root = project();
		await pause();
		const { code, lines, record } = await run(root, ['--quiet'], env);

		expect(code).toBe(1);
		expect(record.verdict).toBe('out of date');
		expect(record.results.map(({ status }) => status)).toEqual(['passed', 'passed', 'passed']);
		expect(lines[0]).toMatch(/^Verify: out of date \(the checks passed/);
		expect(record.writtenDuringRun).toEqual([file]);
		expect(recordState(record, tree(root)!)).toBe('out of date');
	});

	it('says it is waiting for the lock', async () => {
		const lock = temporary();
		write(lock, 'wobble-heavy.lock/pid', String(process.pid));
		const { done, output } = start(project(), ['--quiet'], {}, lock);
		await vi.waitFor(() => expect(output()).toContain('waiting for heavy lock'), {
			timeout: 20_000
		});
		rmSync(join(lock, 'wobble-heavy.lock'), { recursive: true });

		expect(await done).toBe(0);
		const [waiting, verdict, ...rest] = output().trimEnd().split('\n');
		expect(waiting).toBe(`waiting for heavy lock held by ${process.pid}`);
		expect(verdict).toBe('Verify: passed');
		expect(rest.length).toBeLessThan(14);
		expect(existsSync(join(lock, 'wobble-heavy.lock'))).toBe(false);
	});

	it('names the failed browser test and writes the summary to a job page', async () => {
		const root = project();
		write(root, 'src/lib/features/workers/new.svelte', '');
		const page = join(temporary(), 'summary.md');
		const { code, record } = await run(root, ['--e2e-only', '--quiet', '--summary', page]);

		expect(code).toBe(1);
		expect(record.results).toMatchObject([
			{
				check: 'e2e:workers',
				files: { regular: ['x.spec.ts'] },
				e2e: [{ suite: 'regular', discovered: 3, executed: 2 }]
			}
		]);
		expect(record.firstFailure).toMatchObject({
			file: 'x.spec.ts',
			title: 'a group › breaks',
			rerun: `WOBBLE_E2E_FILES='{"regular":["x.spec.ts"]}' scripts/e2e-all.sh regular`
		});
		const summary = readFileSync(page, 'utf8');
		expect(summary).toContain('Test: a group › breaks');
		expect(summary).toContain('regular 2/3');
		expect(summary).not.toContain('secret page text');
	});

	it("leaves a failed browser run's report where CI collects it, without attachments", async () => {
		const root = project();
		write(root, 'src/lib/features/workers/new.svelte', '');
		// What CI's e2e job sets, though verify gives each browser check a run directory of its own.
		await run(root, ['--e2e-only', '--quiet'], { WOBBLE_E2E_RUN_DIR: 'test-results/run' });
		// A full run writes here instead (e2e-all.sh).
		write(root, 'test-results/run/ui/results.json', '{"suites":[]}');
		const collect = spawnSync(resolve('scripts/e2e-reports.sh'), { cwd: root, encoding: 'utf8' });

		expect(collect.status, collect.stderr).toBe(0);
		expect(readdirSync(join(root, 'e2e-reports')).sort()).toEqual([
			'e2e-workers-regular.json',
			'ui.json'
		]);
		const report = readFileSync(join(root, 'e2e-reports/e2e-workers-regular.json'), 'utf8');
		expect(report).toContain('breaks');
		expect(report).not.toContain('trace.zip');
	});
});

describe('what a run compares with', { timeout: 30_000 }, () => {
	const commit = (root: string, file: string) => {
		write(root, file, 'change\n');
		git(root, 'add', '-A');
		git(root, 'commit', '--quiet', '-m', file);
	};
	const plan = async (root: string, args: string[] = []) => {
		const started = start(root, ['--dry-run', ...args]);
		const code = await started.done;
		return { code, output: started.output(), errors: started.errors() };
	};

	/** A project on a branch `work`, with a Rust change committed past `origin/main`. */
	function committed() {
		const root = project();
		git(root, 'switch', '--quiet', '-c', 'work');
		commit(root, 'crates/x.rs');
		return root;
	}

	it('counts committed work, though the local main has no commit in common', async () => {
		const root = committed();
		// What a shallow clone with an old `main` looks like to Git.
		const orphan = git(root, 'commit-tree', 'HEAD^{tree}', '-m', 'unrelated').trim();
		git(root, 'branch', '--force', 'main', orphan);
		const { code, output } = await plan(root);

		expect(code).toBe(0);
		expect(output).toContain('test:rust');
	});

	it('counts committed work, though the local main already holds it', async () => {
		const root = committed();
		git(root, 'branch', '--force', 'main', 'HEAD');

		expect((await plan(root)).output).toContain('test:rust');
	});

	it.each([
		['there is no origin/main', ['update-ref', '-d', 'refs/remotes/origin/main']],
		['origin/main has no commit in common', ['update-ref', 'refs/remotes/origin/main', 'orphan']]
	])('runs nothing when %s', async (_, change) => {
		const root = committed();
		git(root, 'branch', '--force', 'main', 'origin/main');
		git(root, 'branch', 'orphan', git(root, 'commit-tree', 'HEAD^{tree}', '-m', 'x').trim());
		git(root, ...change);
		const { code, output, errors } = await plan(root);

		expect(code).toBe(1);
		expect(output).toBe('');
		expect(errors).toContain('No common commit with origin/main');

		const named = await plan(root, ['--base', 'main']);
		expect(named.code).toBe(0);
		expect(named.output).toContain('test:rust');
	});

	it.each([
		['a base that names no commit', ['--base', 'orign/main']],
		['a base that only names a folder', ['--base', 'crates']]
	])('runs nothing with %s', async (_, args) => {
		const { code, output, errors } = await plan(committed(), args);

		expect(code).toBe(1);
		expect(output).toBe('');
		expect(errors).toContain('No checks ran');
	});

	it('counts a moved file under its old path and its new one', async () => {
		const root = committed();
		git(root, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
		mkdirSync(join(root, 'docs'));
		git(root, 'mv', 'crates/x.rs', 'docs/x.rs');

		const { output } = await plan(root);
		expect(output).toContain('2 changed path(s)');
		expect(output).toContain('test:rust');
	});

	it('advises a fetch that creates origin/main in a single-branch clone', async () => {
		const origin = committed();
		git(origin, 'branch', '--force', 'main', 'HEAD~1');
		const root = join(temporary(), 'clone');
		git(origin, 'clone', '--quiet', '--depth=1', '--branch=work', `file://${origin}`, root);
		const { errors } = await plan(root);

		const advised = errors.match(/`git (fetch [^`]+)`/)![1].split(' ');
		git(root, ...advised, '--unshallow');
		expect((await plan(root)).output).toContain('test:rust');
	});

	it('takes the base as one word with an equals sign too', async () => {
		const { output } = await plan(committed(), ['--base=HEAD']);

		expect(output).toContain('0 changed path(s)');
	});

	it.each([['--base'], ['--base=']])('runs nothing when %s names nothing', async (arg) => {
		const { code, output, errors } = await plan(committed(), [arg]);

		expect(code).toBe(1);
		expect(output).toBe('');
		expect(errors).toContain('--base needs a value');
	});

	it('runs nothing when Git cannot list the changed files', async () => {
		const root = committed();
		write(root, '.git/index', 'not an index\n');
		const { code, output, errors } = await plan(root, ['--base', 'HEAD']);

		expect(code).toBe(1);
		expect(output).toBe('');
		expect(errors).toContain('No checks ran');
	});
});

// The real hook and its scripts in a throwaway repository, pushing to a bare one. The npm checks
// are stand-ins that note that they ran.
describe('a push', { timeout: 60_000 }, () => {
	const hookFiles = [
		'.githooks/pre-push',
		...[
			'check-commit-identity.sh',
			'check-pushed-leaks.sh',
			'check-e2e-settings-writes.mjs',
			'check-fixture-pii.mjs',
			'check-old-names.mjs',
			'verified-push.ts',
			'verify-record.ts'
		].map((name) => `scripts/${name}`)
	];
	const standIn = `
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
const name = process.argv[2];
appendFileSync('ignored/ran', name + ' ');
if (name === 'check' && process.env.PUT_BACK) {
	const content = readFileSync('tracked.txt');
	writeFileSync('tracked.txt', 'for a moment');
	writeFileSync('tracked.txt', content);
}
if (name === 'check' && process.env.INSTALL) writeFileSync('node_modules/.package-lock.json', 'new');
if (existsSync('bad-' + name) || process.env.FAIL === name) process.exit(3);
`;
	const everything = 'lint check test';

	function clone() {
		const root = repository({
			'.gitignore': 'ignored/\ntest-results/\nnode_modules/\n',
			'package.json': JSON.stringify({
				type: 'module',
				scripts: Object.fromEntries(
					['lint', 'check', 'test'].map((name) => [name, `node check.mjs ${name}`])
				)
			}),
			'check.mjs': standIn,
			'e2e/areas.json': JSON.stringify({}),
			'e2e/suites.json': JSON.stringify({ isolated: [], mapping: [] }),
			'e2e/x.spec.ts': '',
			...Object.fromEntries(hookFiles.map((file) => [file, readFileSync(file, 'utf8')]))
		});
		for (const file of hookFiles) chmodSync(join(root, file), 0o755);
		write(root, 'node_modules/.package-lock.json', 'installed');
		write(root, 'ignored/ran', '');
		const origin = temporary();
		git(origin, 'init', '--quiet', '--bare');
		git(root, 'remote', 'add', 'origin', origin);
		git(root, 'config', 'core.hooksPath', '.githooks');
		git(root, 'config', 'user.name', 'Test');
		git(root, 'config', 'user.email', '1+test@users.noreply.github.com');
		git(root, 'switch', '--quiet', '-c', 'work');
		change(root, 'first\n');
		return root;
	}

	/** Commit `content`, plus anything else that is lying around, under the identity check's eye. */
	function change(root: string, content: string) {
		write(root, 'tracked.txt', content);
		commitAll(root);
	}
	function commitAll(root: string) {
		git(root, 'add', '-A');
		const run = spawnSync('git', ['commit', '--quiet', '--allow-empty', '-m', 'x'], { cwd: root });
		expect(run.status).toBe(0);
	}

	/** Unlike `git`, keeps the clone's own identity for the committer. */
	const amend = (root: string, ...args: string[]) => {
		const run = spawnSync('git', ['commit', '--quiet', '--amend', '--no-edit', ...args], {
			cwd: root
		});
		expect(run.status).toBe(0);
	};

	const verified = async (root: string, args: string[] = [], env: Record<string, string> = {}) => {
		const started = start(root, ['--quiet', '--base', 'HEAD', ...args], env);
		await started.done;
		return started;
	};

	let branch = 0;
	function push(root: string, refs = ['HEAD'], env: Record<string, string> = {}) {
		write(root, 'ignored/ran', '');
		// An empty ref deletes the branch.
		const specs = refs.map((ref) => (ref ? `${ref}:refs/heads/topic-${++branch}` : ':old'));
		const run = spawnSync('git', ['push', 'origin', ...specs], {
			cwd: root,
			encoding: 'utf8',
			env: {
				...process.env,
				PATH: `${dirname(process.execPath)}:${process.env.PATH}`,
				WOBBLE_DENYLIST: join(root, 'ignored/denylist'),
				...env
			}
		});
		return {
			code: run.status,
			output: run.stdout + run.stderr,
			ran: readFileSync(join(root, 'ignored/ran'), 'utf8').trim()
		};
	}

	/** The push went through, and only after all three checks ran in the hook. */
	function expectAll({ code, output, ran }: ReturnType<typeof push>) {
		expect(code, output).toBe(0);
		expect(ran).toBe(everything);
	}

	const records = (root: string) =>
		readdirSync(join(root, 'test-results/verify'))
			.filter((name) => name.endsWith('.json'))
			.map((name) => join(root, 'test-results/verify', name));
	const rewrite = (path: string, edit: (record: VerifyRecord) => void) => {
		const saved: VerifyRecord = JSON.parse(readFileSync(path, 'utf8'));
		edit(saved);
		writeFileSync(path, JSON.stringify(saved));
	};

	/** A repository whose committed files have just passed `verify`. */
	async function proven() {
		const root = clone();
		change(root, 'two\n');
		await verified(root);
		return root;
	}

	it('does not repeat checks that passed on the files then committed', async () => {
		const root = clone();
		write(root, 'tracked.txt', 'two\n');
		await verified(root);
		commitAll(root);
		const { code, output, ran } = push(root);

		expect(code, output).toBe(0);
		expect(ran).toBe('');
		expect(output).toContain('not repeated');
		expect(output).not.toContain('went on to fail');
	});

	it('does not repeat them when a later check failed, and says which', async () => {
		const root = clone();
		write(root, 'crates/x.rs', 'x\n');
		// No Cargo project here, so the Rust check fails.
		await verified(root);
		commitAll(root);
		const { code, output, ran } = push(root);

		expect(code, output).toBe(0);
		expect(ran).toBe('');
		expect(output).toContain('went on to fail at test:rust');
	});

	it('runs them when there is no record', () => {
		expectAll(push(clone()));
	});

	it('runs them after a one-byte change', async () => {
		const root = await proven();
		change(root, 'twO\n');

		expectAll(push(root));
	});

	it('runs them when a file that was checked is left out of the commit', async () => {
		const root = clone();
		write(root, 'tracked.txt', 'two\n');
		write(root, 'left-out.txt', 'x\n');
		await verified(root);
		git(root, 'add', 'tracked.txt');
		spawnSync('git', ['commit', '--quiet', '-m', 'part'], { cwd: root });

		expectAll(push(root));
	});

	it('runs them, and refuses, when the unit tests failed', async () => {
		const root = clone();
		write(root, 'bad-test', '');
		await verified(root);
		commitAll(root);
		const { code, ran } = push(root);

		expect(code).not.toBe(0);
		expect(ran).toBe(everything);
	});

	it.each([
		[
			'other packages are installed',
			(root: string) => write(root, 'node_modules/.package-lock.json', 'other')
		],
		[
			'the installed packages cannot be read',
			(root: string) => rmSync(join(root, 'node_modules'), { recursive: true })
		],
		[
			'another Node made the record',
			(root: string) => rewrite(records(root)[0], (saved) => (saved.versions.node = 'v1'))
		],
		['the record is damaged', (root: string) => writeFileSync(records(root)[0], '{')],
		[
			'another record is damaged',
			(root: string) => write(root, 'test-results/verify/verify-x.json', '{}')
		],
		[
			'the record is partial',
			(root: string) =>
				rewrite(records(root)[0], (saved) => (saved.results = saved.results.slice(0, 2)))
		]
	])('runs them when %s', async (_, spoil) => {
		const root = await proven();
		spoil(root);

		expectAll(push(root));
	});

	it.each([
		['only the browser checks ran', ['--e2e-only'], {}],
		['a file was edited and put back during the run', [], { PUT_BACK: '1' }],
		['packages were installed during the run', [], { INSTALL: '1' }]
	])('runs them when %s', async (_, args, env) => {
		const root = clone();
		await pause();
		await verified(root, args, env);
		// Back to what was there before the run, where it installed others.
		write(root, 'node_modules/.package-lock.json', 'installed');

		expectAll(push(root));
	});

	it.each(['failed', 'was interrupted'])(
		'runs them when a newer run of the same files %s',
		async (how) => {
			const root = await proven();
			const [passed] = records(root);
			await verified(root, [], { FAIL: 'test' });
			const newer = records(root).find((path) => path !== passed)!;
			if (how === 'was interrupted') rewrite(newer, (saved) => (saved.verdict = 'unfinished'));
			// A name that sorts before the pass: the commit comes first in it, not the time.
			renameSync(newer, join(dirname(newer), 'verify-0.json'));

			expectAll(push(root));
		}
	);

	it('runs them when any one of the pushed commits is unproven', async () => {
		const root = await proven();

		expectAll(push(root, ['HEAD', 'HEAD~1']));
	});

	it('runs them when only a replacement ref makes the commit look checked', async () => {
		const root = await proven();
		const checked = git(root, 'rev-parse', 'HEAD').trim();
		change(root, 'three\n');
		git(root, 'replace', 'HEAD', checked);

		expectAll(push(root));
	});

	it('runs them when the push only deletes a branch', async () => {
		const root = await proven();
		git(root, 'push', '--quiet', '--no-verify', 'origin', 'HEAD:refs/heads/old');

		expectAll(push(root, ['']));
	});

	it.each([
		['a phone number', `const phone = '${['(312) 867', '4413'].join('-')}';`, /phone pattern/],
		['an old name', ['short', 'Form'].join(''), /contracted name/],
		['a settings write', `'/api/${'settings'}'`, /belong in isolated suites/]
	])('still refuses %s in a new file that verify did not read', async (what, text, message) => {
		const root = clone();
		write(root, what === 'a settings write' ? 'e2e/new.spec.ts' : 'src/new.ts', `${text}\n`);
		await verified(root);
		commitAll(root);
		const { code, output, ran } = push(root);

		expect(code).not.toBe(0);
		expect(output).toMatch(message);
		expect(ran).toBe('');
	});

	it('still checks the commit email and the denylist when it would skip', async () => {
		const root = await proven();
		amend(root, '--author=T <t@example.test>');
		expect(push(root).output).toContain('not a GitHub noreply address');

		amend(root, '--reset-author');
		write(root, 'ignored/denylist', 'two\n');
		const { code, output } = push(root);
		expect(code).not.toBe(0);
		expect(output).toContain('denylist hit');
	});
});
