// @vitest-environment node
// What the denylist workflow runs, and with what, by running its script against stand-in checks.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { git, repository, useThrowawayRepositories, write } from './verify-test-repo.ts';

useThrowawayRepositories();

const workflow = readFileSync('.github/workflows/denylist.yml', 'utf8');
// The last step's script: everything under `run: |`.
const script = workflow.split(/\n {8}run: \|\n/)[1];

const check = 'scripts/check-denylist-hashes.mjs';
/** A check that says whose copy it is and what it was given, and fails when told to. */
const standIn = (name: string) =>
	`console.log(JSON.stringify(['${name}', ...process.argv.slice(2)]));\n` +
	`process.exitCode = process.env.FAIL === '${name}' ? 1 : 0;\n`;

/** A branch off a `main` that holds the check. `onBranch` is what the branch commits. */
function branch(onBranch: Record<string, string> = { 'a.txt': 'a\n' }) {
	const dir = repository({ [check]: standIn('main') });
	git(dir, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
	const commit = (files: Record<string, string>) => {
		for (const [file, content] of Object.entries(files)) write(dir, file, content);
		git(dir, 'add', '--all');
		git(dir, 'commit', '--quiet', '-m', 'change');
	};
	commit(onBranch);
	return { dir, commit };
}

/** Runs the step as Actions would, and returns its status and each copy of the check that ran. */
function run(dir: string, env: Record<string, string> = {}) {
	const done = spawnSync('bash', ['-e', '-c', script], {
		cwd: dir,
		env: { PATH: process.env.PATH, BASE_SHA: 'aaa', HEAD_SHA: 'bbb', PR: '7', ...env },
		encoding: 'utf8'
	});
	const ran = done.stdout
		.split('\n')
		.filter((line) => line.startsWith('['))
		.map((line) => JSON.parse(line) as string[]);
	return { status: done.status, ran };
}

// A pull request is read from `main`, not from its base `aaa`, which may be another branch.
const args = ['--range', 'refs/remotes/origin/main..bbb', '--pr', '7'];

describe('the denylist workflow', () => {
	it("runs main's copy with the commits and number, and fails when it does", () => {
		const { dir } = branch();
		expect(run(dir)).toEqual({ status: 0, ran: [['main', ...args]] });
		expect(run(dir, { FAIL: 'main' })).toEqual({ status: 1, ran: [['main', ...args]] });
	});

	it('does not let a changed copy decide, and does not run it after a failure', () => {
		const { dir } = branch({ [check]: standIn('branch') });
		expect(run(dir, { FAIL: 'main' })).toEqual({ status: 1, ran: [['main', ...args]] });
	});

	it('also runs a changed copy, which can fail the job', () => {
		const { dir } = branch({ [check]: standIn('branch') });
		const both = [
			['main', ...args],
			['branch', ...args]
		];
		expect(run(dir)).toEqual({ status: 0, ran: both });
		expect(run(dir, { FAIL: 'branch' })).toEqual({ status: 1, ran: both });
	});

	it("runs only main's copy for a branch that is behind it", () => {
		const { dir } = branch();
		// `main` moves on to a newer check, which this branch does not have.
		git(dir, 'switch', '--quiet', '--detach', 'refs/remotes/origin/main');
		write(dir, check, standIn('newer main'));
		git(dir, 'commit', '--quiet', '-am', 'newer');
		git(dir, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
		git(dir, 'switch', '--quiet', '-');
		expect(run(dir).ran).toEqual([['newer main', ...args]]);
	});

	it('is not fooled by a tag named like main', () => {
		const { dir } = branch({ [check]: standIn('branch') });
		git(dir, 'tag', 'origin/main');
		expect(run(dir, { FAIL: 'main' }).status).toBe(1);
		expect(run(dir).ran.map(([name]) => name)).toEqual(['main', 'branch']);
	});

	it('allows a missing secret only where the run gets none, and a push has no number', () => {
		const { dir } = branch();
		expect(run(dir, { NO_SECRETS: 'true' }).ran[0]).toContain('--allow-missing');
		expect(run(dir, { NO_SECRETS: 'false', PR: '' }).ran).toEqual([
			['main', '--range', 'aaa..bbb']
		]);
	});

	it('hands over the secret, all history and the current pull request text', () => {
		expect(workflow).toContain('DENYLIST_HASHES: ${{ secrets.DENYLIST_HASHES }}');
		expect(workflow).toContain('GITHUB_TOKEN: ${{ github.token }}');
		expect(workflow).toContain('fetch-depth: 0');
		expect(workflow).toContain('pull-requests: read');
		expect(workflow).toContain('types: [opened, synchronize, reopened, edited]');
		expect(workflow).toContain(
			"NO_SECRETS: ${{ github.event_name == 'pull_request' && (github.event.pull_request.head.repo.full_name != github.repository || github.actor == 'dependabot[bot]') }}"
		);
		// The log prints a step's `env`, so the PR's own words must not be in it.
		expect(workflow).not.toMatch(/pull_request\.(title|body|head\.ref)/);
		expect(workflow).not.toContain('continue-on-error');
	});
});
