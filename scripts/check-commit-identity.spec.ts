import { execFileSync, spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';

const root = join(__dirname, '..');
const script = join(__dirname, 'check-commit-identity.sh');
const good = '1+someone@users.noreply.github.com';
const bot = '2+dependabot[bot]@users.noreply.github.com';
const bad = 'someone@example.test';
const name = 'Made Up Person';

// The pre-commit hook runs this spec with GIT_DIR, GIT_INDEX_FILE and GIT_AUTHOR_* set, which would
// point the scratch repository's commands at the real one. Drop them, and the machine's config.
const clean = Object.fromEntries(
	Object.entries(process.env).filter(([key]) => !key.startsWith('GIT_'))
);

let repo: string;

function env(author: string, committer = author) {
	return {
		...clean,
		GIT_CONFIG_GLOBAL: '/dev/null',
		GIT_CONFIG_NOSYSTEM: '1',
		GIT_AUTHOR_NAME: name,
		GIT_AUTHOR_EMAIL: author,
		GIT_COMMITTER_NAME: name,
		GIT_COMMITTER_EMAIL: committer
	};
}

function git(args: string[], author = good, committer = author) {
	return execFileSync('git', args, { cwd: repo, env: env(author, committer), encoding: 'utf8' });
}

function commit(author = good, committer = author) {
	git(['commit', '-q', '--allow-empty', '--no-verify', '-m', 'x'], author, committer);
	return git(['rev-parse', 'HEAD']).trim();
}

function check(args: string[], author = good, committer = author) {
	const run = spawnSync(script, args, { cwd: repo, env: env(author, committer), encoding: 'utf8' });
	return { status: run.status, output: run.stdout + run.stderr };
}

beforeEach(() => {
	repo = mkdtempSync(join(tmpdir(), 'commit-identity-'));
	git(['init', '-q']);
});

afterEach(() => rmSync(repo, { recursive: true, force: true }));

describe('check-commit-identity.sh', () => {
	it('accepts noreply authors, and GitHub as committer of a merge or web edit', () => {
		const base = commit();
		commit(good);
		commit(bot, 'noreply@github.com');
		expect(check([`${base}..HEAD`]).status).toBe(0);
		expect(check(['current']).status).toBe(0);
	});

	it.each([
		['author', bad, good],
		['committer', good, bad],
		['author', 'noreply@github.com', good],
		['author', 'noreply@example.test', good],
		['author', `${good}.example.test`, good],
		['author', '', good]
	])('refuses a commit by its %s, naming only the commit id', (who, author, committer) => {
		const base = commit();
		const id = commit(author, committer);
		const run = check([`${base}..HEAD`]);
		expect(run.status).toBe(1);
		expect(run.output).toContain(`${id}: the ${who} email`);
		expect(run.output).not.toContain(bad);
		expect(run.output).not.toContain(name);
	});

	it('fails when it cannot list the commits', () => {
		expect(check(['no-such-commit..HEAD']).status).toBe(2);
	});

	it('refuses to commit through the pre-commit hook', () => {
		for (const file of ['.githooks/pre-commit', 'scripts/check-commit-identity.sh']) {
			mkdirSync(join(repo, dirname(file)), { recursive: true });
			copyFileSync(join(root, file), join(repo, file));
			chmodSync(join(repo, file), 0o755);
		}
		git(['config', 'core.hooksPath', '.githooks']);
		const attempt = (author: string) =>
			spawnSync('git', ['commit', '--allow-empty', '-m', 'x'], {
				cwd: repo,
				env: env(author),
				encoding: 'utf8'
			});

		const refused = attempt(bad);
		expect(refused.status).not.toBe(0);
		expect(refused.stderr).toContain('git config user.email');
		expect(refused.stderr).not.toContain(bad);
		expect(refused.stderr).not.toContain(name);
		expect(attempt(good).status).toBe(0);
	});
});
