// `npm run handoff` against throwaway repositories holding hand-written verification records.
import { spawnSync } from 'node:child_process';
import {
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { snapshot, writeRecord, type VerifyRecord } from './verify-record.ts';

const handoff = resolve('scripts/handoff.ts');
const temps: string[] = [];

// A git hook exports GIT_DIR and friends, which would aim every command at this repository.
beforeAll(() => {
	for (const name of Object.keys(process.env)) {
		if (name.startsWith('GIT_')) vi.stubEnv(name, undefined);
	}
});
afterAll(() => {
	vi.unstubAllEnvs();
	for (const temp of temps) rmSync(temp, { recursive: true, force: true });
});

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

/** A branch `work`, one commit past `origin/main`. */
function repository() {
	const root = mkdtempSync(join(tmpdir(), 'wobble-handoff-spec-'));
	temps.push(root);
	git(root, 'init', '--quiet', '--initial-branch=main');
	write(root, '.gitignore', 'test-results/\n');
	write(root, 'tracked.txt', 'one\n');
	git(root, 'add', '-A');
	git(root, 'commit', '--quiet', '-m', 'start');
	git(root, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
	git(root, 'switch', '--quiet', '-c', 'work');
	write(root, 'committed.txt', 'done\n');
	git(root, 'add', '-A');
	git(root, 'commit', '--quiet', '-m', 'first step');
	return root;
}

const failure = {
	check: 'test',
	log: 'test-results/verify/run-1/test.log',
	rerun: 'npm run test'
};

/** Save the record of a run over the files as they are now. */
function record(root: string, changes: Partial<VerifyRecord> = {}, name = 'verify-1') {
	const tree = snapshot(root)!.tree;
	mkdirSync(join(root, 'test-results/verify'), { recursive: true });
	writeRecord(join(root, `test-results/verify/${name}.json`), {
		revision: git(root, 'rev-parse', 'HEAD').trim(),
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
		startedAt: '2026-01-01T10:00:00.000Z',
		finishedAt: '2026-01-01T10:01:00.000Z',
		durationMs: 60_000,
		versions: { node: 'v22' },
		workers: '1',
		fingerprint: { start: tree, end: tree },
		writtenDuringRun: [],
		results: [{ check: 'lint', status: 'passed', durationMs: 1, log: 'lint.log' }],
		firstFailure: null,
		verdict: 'passed',
		...changes
	});
}

const failed = (): Partial<VerifyRecord> => ({
	verdict: 'failed',
	results: [
		{ check: 'lint', status: 'passed', durationMs: 1, log: 'lint.log' },
		{ check: 'test', status: 'failed', durationMs: 1, log: failure.log }
	],
	firstFailure: failure
});

function run(root: string, ...args: string[]) {
	return spawnSync(process.execPath, [handoff, ...args], { cwd: root, encoding: 'utf8' });
}

function lines(root: string, ...args: string[]) {
	const done = run(root, ...args);
	expect(done.status, done.stderr).toBe(0);
	const printed = done.stdout.trimEnd().split('\n');
	expect(printed.length).toBeLessThanOrEqual(45);
	return printed;
}

describe('handoff', { timeout: 30_000 }, () => {
	it('prints the five parts in order, and no pass, when nothing is recorded', () => {
		const root = repository();
		write(root, 'tracked.txt', 'two\n');
		write(root, 'new.txt', 'new\n');
		const printed = lines(root);

		expect(printed).toEqual([
			'Branch: work',
			expect.stringMatching(/^Commit: [0-9a-f]+ first step$/),
			`Base: ${git(root, 'rev-parse', 'main').slice(0, 12)}, where this leaves origin/main`,
			'Changed and new files (3):',
			'  committed.txt',
			'  new.txt',
			'  tracked.txt',
			'Last result: none, there is no record in test-results/verify/',
			'First failure: unknown, nothing is recorded',
			'Unresolved decision: none given, check the issue'
		]);
		expect(printed.join('\n')).not.toContain('passed');
	});

	it('says so, and does not fall back to the local main, without origin/main', () => {
		const root = repository();
		git(root, 'update-ref', '-d', 'refs/remotes/origin/main');

		expect(lines(root)).toContain('Base: HEAD, no common commit with origin/main');
	});

	it('calls a result current while the files are the ones it checked', () => {
		const root = repository();
		record(root);
		const printed = lines(root);

		expect(printed).toContain('Last result: current, passed, finished 2026-01-01 10:01:00 UTC');
		expect(printed).toContain('  Checks: lint passed');
		expect(printed).toContain('First failure: none in that run');
	});

	it('gives the first failure, how to run it again and its log', () => {
		const root = repository();
		record(root, failed());
		const printed = lines(root);

		expect(printed).toContain('Last result: current, failed, finished 2026-01-01 10:01:00 UTC');
		expect(printed).toContain('  Checks: lint passed, test failed');
		expect(printed.slice(-4)).toEqual([
			'First failure: test',
			'  Re-run: npm run test',
			`  Log: ${failure.log}`,
			'Unresolved decision: none given, check the issue'
		]);
	});

	it('lists what changed since an out-of-date result', () => {
		const root = repository();
		write(root, 'removed.txt', 'here\n');
		record(root, { writtenDuringRun: ['committed.txt'] });
		write(root, 'tracked.txt', 'two\n');
		write(root, 'later.txt', 'new\n');
		rmSync(join(root, 'removed.txt'));
		const printed = lines(root);

		expect(printed).toContain(
			'Last result: out of date (the checks passed, but the files changed), ' +
				'finished 2026-01-01 10:01:00 UTC'
		);
		const from = printed.indexOf('  Changed since (4):');
		expect(printed.slice(from + 1, from + 5)).toEqual([
			'    committed.txt',
			'    later.txt',
			'    removed.txt',
			'    tracked.txt'
		]);
		expect(printed.join('\n')).not.toContain('current');
	});

	/** The record of a run stopped while `test` ran: it has no end tree. */
	function unfinished(root: string) {
		record(root, {
			verdict: 'unfinished',
			finishedAt: null,
			fingerprint: { start: snapshot(root)!.tree, end: null },
			results: [
				{ check: 'lint', status: 'passed', durationMs: 1, log: 'lint.log' },
				{ check: 'test', status: 'running', durationMs: 0, log: failure.log }
			]
		});
	}

	it('shows how far an unfinished run got', () => {
		const root = repository();
		unfinished(root);
		const printed = lines(root);

		expect(printed).toContain('Last result: unfinished, started 2026-01-01 10:00:00 UTC');
		expect(printed).toContain('  Checks: lint passed, test running');
		expect(printed).toContain('First failure: none recorded, the run did not finish');
		expect(printed.join('\n')).not.toContain('Changed since');
	});

	it('lists what changed after an unfinished run started', () => {
		const root = repository();
		unfinished(root);
		write(root, 'tracked.txt', 'two\n');
		const printed = lines(root);

		const from = printed.indexOf('  Changed since (1):');
		expect(from).toBeGreaterThan(0);
		expect(printed[from + 1]).toBe('    tracked.txt');
	});

	it('reads a record from before fingerprints as none', () => {
		const root = repository();
		// As verify.mjs wrote it before it dated a run by its tree.
		write(
			root,
			'test-results/verify/verify-old.json',
			JSON.stringify({
				startedAt: '2026-01-01T10:00:00.000Z',
				results: [{ check: 'lint', status: 'passed' }],
				verdict: 'passed'
			})
		);
		const printed = lines(root);

		expect(printed).toContain('Last result: none, there is no record in test-results/verify/');
		expect(printed.join('\n')).not.toContain('passed');
	});

	it('reads the run that started last, whatever its file is called', () => {
		const root = repository();
		record(root, { startedAt: '2026-01-02T10:00:00.000Z', ...failed() }, 'verify-a');
		record(root, {}, 'verify-b');

		expect(lines(root)).toContain('First failure: test');
	});

	it('stays within 45 lines, counting the files it leaves out', () => {
		const root = repository();
		record(root, {
			...failed(),
			firstFailure: { ...failure, file: 'x.spec.ts', title: 'a group\nbreaks' }
		});
		for (let file = 10; file < 40; file++) write(root, `new-${file}.txt`, 'new\n');
		const printed = lines(root, '--note', 'first line\nsecond line');

		expect(printed).toContain('Changed and new files (31):');
		expect(printed).toContain('  and 11 more');
		expect(printed).toContain('  Changed since (30):');
		expect(printed).toContain('    and 22 more');
		expect(printed).toContain('  Test: e2e/x.spec.ts a group breaks');
		expect(printed.at(-1)).toBe('Unresolved decision: first line second line');
	});

	it('refuses a note that npm has stripped of its option', () => {
		const done = run(repository(), 'keep the old name?');

		expect(done.status).not.toBe(0);
		expect(done.stdout).toBe('');
	});

	it('changes nothing under test-results/', () => {
		const root = repository();
		record(root, failed());
		write(root, 'test-results/verify/run-1/test.log', 'output\n');
		const state = () =>
			(readdirSync(join(root, 'test-results'), { recursive: true }) as string[])
				.sort()
				.map((name) => {
					const path = join(root, 'test-results', name);
					const stat = statSync(path);
					return [name, stat.mtimeMs, stat.isFile() ? readFileSync(path, 'utf8') : null];
				});
		const before = state();
		write(root, 'tracked.txt', 'two\n');
		lines(root);

		expect(state()).toEqual(before);
	});
});
