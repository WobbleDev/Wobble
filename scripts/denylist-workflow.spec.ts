// @vitest-environment node
// What the denylist workflow hands the check, by running its script against a stand-in.
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { temporary, useThrowawayRepositories, write } from './verify-test-repo.ts';

useThrowawayRepositories();

const workflow = readFileSync('.github/workflows/denylist.yml', 'utf8');
// The last step's script: everything under `run: |`.
const script = workflow.split(/\n {8}run: \|\n/)[1];

/** Runs the step as Actions would, with a check that lists what it was given and then fails. */
function run(env: Record<string, string>) {
	const dir = temporary();
	write(
		dir,
		'scripts/check-denylist-hashes.mjs',
		'console.log(JSON.stringify(process.argv.slice(2)));\nprocess.exitCode = 1;\n'
	);
	const done = spawnSync('bash', ['-e', '-c', script], {
		cwd: dir,
		env: { PATH: process.env.PATH, ...env },
		encoding: 'utf8'
	});
	return { status: done.status, args: JSON.parse(done.stdout) as string[] };
}

describe('the denylist workflow', () => {
	it('passes a pull request its commits and number, and fails when the check does', () => {
		const pr = run({ BASE_SHA: 'aaa', HEAD_SHA: 'bbb', PR: '7', NO_SECRETS: 'false' });
		expect(pr).toEqual({ status: 1, args: ['--range', 'aaa..bbb', '--pr', '7'] });
	});

	it('allows a missing secret only where the run gets none', () => {
		const fork = run({ BASE_SHA: 'aaa', HEAD_SHA: 'bbb', PR: '7', NO_SECRETS: 'true' });
		expect(fork.args).toContain('--allow-missing');
		const push = run({ BASE_SHA: 'aaa', HEAD_SHA: 'bbb', PR: '', NO_SECRETS: 'false' });
		expect(push.args).toEqual(['--range', 'aaa..bbb']);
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
