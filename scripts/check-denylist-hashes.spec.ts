// @vitest-environment node
// The CI denylist check, run for real in a throwaway repository with made-up names only.
import { execFile, spawnSync } from 'node:child_process';
import { rmSync } from 'node:fs';
import { createServer } from 'node:http';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
// @ts-expect-error plain ESM script without types
import { entriesForPattern } from './denylist-hash.mjs';
import { git, repository, temporary, useThrowawayRepositories, write } from './verify-test-repo.ts';

useThrowawayRepositories();

const script = join(__dirname, 'check-denylist-hashes.mjs');
// Put together at run time, so that the guards do not flag this file. All made up.
const listed = ['Zyxa', 'Placeholder'].join(' ');
const secret: string = entriesForPattern(listed).join('\n');

const env = (hashes: string, extra: Record<string, string> = {}) => ({
	...process.env,
	GITHUB_ACTIONS: '',
	DENYLIST_HASHES: hashes,
	...extra
});

function check(dir: string, args: string[] = [], hashes = secret) {
	const run = spawnSync('node', [script, ...args], {
		cwd: dir,
		env: env(hashes),
		encoding: 'utf8'
	});
	const output = run.stdout + run.stderr;
	// Whatever happens, neither the name nor a hash may be printed.
	expect(output.toLowerCase()).not.toContain('zyxa');
	for (const entry of secret.split('\n')) expect(output).not.toContain(entry.slice(2));
	return { status: run.status, output };
}

/** A repository with one clean commit, and the range that reads what is committed after it. */
function base() {
	const dir = temporary();
	repository({ 'a.txt': 'nobody\n' }, dir);
	const from = git(dir, 'rev-parse', 'HEAD').trim();
	const commit = (file: string, content: string, message = 'change') => {
		write(dir, file, content);
		git(dir, 'add', '--all');
		git(dir, 'commit', '--quiet', '-m', message);
	};
	return { dir, commit, range: ['--range', `${from}..HEAD`] };
}

describe('the CI denylist check', { timeout: 60_000 }, () => {
	it('passes a clean change, saying how much it read', () => {
		const { dir, commit, range } = base();
		commit('b.txt', 'still nobody\n');
		const { status, output } = check(dir, range);
		expect(status, output).toBe(0);
		expect(output).toContain('self-test passed');
		expect(output).toContain(`${secret.split('\n').length} hash entries`);
		expect(output).toContain('1 commits');
	});

	it('fails on a name in a file, with one total and no file name or kind', () => {
		const { dir, commit, range } = base();
		commit('people.txt', `${listed}\n`);
		const { status, output } = check(dir, range);
		expect(status).toBe(1);
		expect(output).toContain('FAILED. 1 hit(s).');
		expect(output).not.toContain('people.txt');
		expect(output).not.toContain('line(s)');
		const where = check(dir, [...range, '--where']).output;
		expect(where).toContain('1 line(s) in files, 0 file name(s), 0 commit(s)');
		expect(where).toContain('people.txt: line 1');
	});

	it('fails on a name that a later commit removed, and on one in a commit message', () => {
		const { dir, commit, range } = base();
		commit('gone.txt', `${listed}\n`);
		rmSync(join(dir, 'gone.txt'));
		commit('b.txt', 'b\n', `remove ${listed}`);
		const { status, output } = check(dir, [...range, '--where']);
		expect(status).toBe(1);
		expect(output).toContain('1 line(s) in files, 0 file name(s), 1 commit(s)');
	});

	it('reads a commit message past its first line, wrapped, and the email addresses', () => {
		const { dir, commit, range } = base();
		commit('b.txt', 'b\n', `change\n\nreported by ${listed.replace(' ', '\n')} today`);
		write(dir, 'c.txt', 'c\n');
		git(dir, 'add', '--all');
		const email = `${listed.replace(' ', '.').toLowerCase()}@example.test`;
		git(dir, 'commit', '--quiet', '-m', 'c', '--author', `Test <${email}>`);
		expect(check(dir, range).output).toContain('FAILED. 2 hit(s).');
	});

	it('fails on a name stuck to other text in a commit message', () => {
		const { dir, commit, range } = base();
		commit('b.txt', 'b\n', `${listed}s`);
		expect(check(dir, range).output).toContain('FAILED. 1 hit(s).');
	});

	it('reads a file over 2 MB', () => {
		const { dir, commit, range } = base();
		commit('big.txt', `${'nobody here\n'.repeat(200_000)}${listed}\n`);
		expect(check(dir, range).output).toContain('FAILED. 1 hit(s).');
	});

	it('reads the whole tree for whole words, camelCase and accents included', () => {
		const { dir, commit } = base();
		commit('old.ts', `const a = get${listed.replace(' ', '')}Row;\n`);
		commit('accent.txt', `${listed.replace('a P', 'á P')}\n`);
		commit('glued.txt', `${listed}s\n`);
		// Without a range nothing counts as added, so the stuck-on "s" hides the third.
		expect(check(dir).output).toContain('FAILED. 2 hit(s).');
	});

	it('is not stalled by a long unbroken string', () => {
		const { dir, commit, range } = base();
		const blob = Array.from({ length: 30_000 }, (_, i) => (i * 7919).toString(36)).join('');
		commit('blob.txt', `${blob}${listed.replace(' ', '')}${blob}\n`);
		expect(check(dir, range).output).toContain('FAILED. 1 hit(s).');
	});

	it('fails without hashes, unless the run is one that gets no secrets', () => {
		const { dir } = base();
		const missing = check(dir, [], '');
		expect(missing.status).toBe(1);
		expect(missing.output).toContain('DENYLIST_HASHES is not set');
		const fork = check(dir, ['--allow-missing'], '');
		expect(fork.status).toBe(0);
		expect(fork.output).toContain('NOT CHECKED');
	});

	it('fails on a secret that is not hash entries, even where a missing one is allowed', () => {
		const { dir } = base();
		expect(check(dir, ['--allow-missing'], 'something else').status).toBe(1);
	});

	it('fails on a name stuck to other text, as columns are in a database file', () => {
		const { dir, commit, range } = base();
		commit('data.bin', `\0${listed}2026-12-24${listed.toLowerCase()}s\0`);
		expect(check(dir, range).output).toContain('FAILED. 1 hit(s).');
	});

	it('fails for a pull request without its commits, and in a shallow clone', () => {
		const { dir, commit } = base();
		expect(check(dir, ['--pr', '7']).output).toContain('needs --range');
		commit('b.txt', 'b\n');
		const shallow = temporary();
		git(shallow, 'clone', '--quiet', '--depth', '1', `file://${dir}`, 'copy');
		expect(check(join(shallow, 'copy')).output).toContain('shallow');
	});

	it('fails on a Git error without printing what Git said', () => {
		const { dir } = base();
		const { status, output } = check(dir, ['--range', 'nowhere..HEAD']);
		expect(status).toBe(1);
		expect(output).toContain('could not finish');
		expect(output).not.toContain('fatal');
	});

	/** Run with `--pr 7` against a stand-in for GitHub's API. */
	async function withPullRequest(answers: Record<string, unknown>) {
		const { dir, range } = base();
		const server = createServer((request, response) => {
			const path = new URL(request.url!, 'http://localhost').pathname;
			const answer = answers[path.replace('/repos/o/r/', '')];
			response.writeHead(answer ? 200 : 500).end(JSON.stringify(answer ?? {}));
		});
		await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
		const { port } = server.address() as { port: number };
		try {
			return await new Promise<{ status: number; output: string }>((done) => {
				execFile(
					'node',
					[script, '--pr', '7', ...range],
					{
						cwd: dir,
						env: env(secret, {
							GITHUB_API_URL: `http://127.0.0.1:${port}`,
							GITHUB_REPOSITORY: 'o/r',
							GITHUB_TOKEN: ''
						})
					},
					(error, stdout, stderr) => done({ status: error ? 1 : 0, output: stdout + stderr })
				);
			});
		} finally {
			server.close();
		}
	}

	const comment = (body: string, author_association = 'OWNER') => ({ body, author_association });
	const pullRequest = {
		'pulls/7': { title: 'A change', head: { ref: 'work' }, body: 'Nothing.' },
		'issues/7/comments': [] as unknown[],
		'pulls/7/comments': [] as unknown[],
		'pulls/7/reviews': [] as unknown[]
	};

	it.each([
		['title', { 'pulls/7': { title: listed, head: { ref: 'work' }, body: null } }],
		['branch name', { 'pulls/7': { title: 'x', head: { ref: listed.replace(' ', '-') } } }],
		['description', { 'pulls/7': { title: 'x', head: { ref: 'work' }, body: listed } }],
		['comment', { 'issues/7/comments': [comment(listed)] }],
		['review comment', { 'pulls/7/comments': [comment(listed)] }],
		['review', { 'pulls/7/reviews': [comment(listed)] }]
	])("fails on a name in the pull request's %s", async (_where, changed) => {
		const { status, output } = await withPullRequest({ ...pullRequest, ...changed });
		expect(status, output).toBe(1);
		expect(output).toContain('FAILED. 1 hit(s).');
		expect(output.toLowerCase()).not.toContain('zyxa');
	});

	it('fails on a name stuck to other text in a comment', async () => {
		const answers = { ...pullRequest, 'issues/7/comments': [comment(`${listed}s`)] };
		const { status, output } = await withPullRequest(answers);
		expect(status, output).toBe(1);
	});

	it("does not read a stranger's comment", async () => {
		const answers = { ...pullRequest, 'issues/7/comments': [comment(listed, 'NONE')] };
		const { status, output } = await withPullRequest(answers);
		expect(status, output).toBe(0);
	});

	it('fails when the pull request cannot be read', async () => {
		const { status, output } = await withPullRequest({ 'pulls/7': pullRequest['pulls/7'] });
		expect(status).toBe(1);
		expect(output).toContain('could not finish');
	});
});
