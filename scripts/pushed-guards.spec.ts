// @vitest-environment node
// The pre-push guards judge the commits being pushed, not the checkout: the real hook and its
// scripts in a throwaway repository, pushing to a bare one. The npm checks do nothing here.
import { spawnSync } from 'node:child_process';
import { chmodSync, cpSync, mkdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { git, repository, temporary, useThrowawayRepositories, write } from './verify-test-repo.ts';

useThrowawayRepositories();

// Put together at run time, so that the guards do not flag this file. All made up.
const phone = ['212', '867', '0000'].join('-');
const email = ['worker07', 'sample-corp.io'].join('@');
const oldName = ['committee', 'target'].join('_');
const setting = ['api', 'settings'].join('/');
const listed = ['Zyxa', 'Placeholder'].join(' ');

const hookFiles = [
	'.githooks/pre-push',
	...[
		'check-commit-identity.sh',
		'check-pushed-leaks.sh',
		'check-e2e-settings-writes.mjs',
		'check-fixture-pii.mjs',
		'check-old-names.mjs',
		'git-content.mjs',
		'verified-push.ts',
		'verify-record.ts'
	].map((name) => `scripts/${name}`)
];

describe("a push's guards", { timeout: 60_000 }, () => {
	let built: string | undefined;

	/** A repository on branch `work`, level with the bare one it pushes to. */
	function clone() {
		built ??= build();
		const dir = temporary();
		cpSync(built, dir, { recursive: true });
		return join(dir, 'work');
	}

	function build() {
		const dir = temporary();
		const root = join(dir, 'work');
		mkdirSync(root);
		repository(
			{
				'package.json': JSON.stringify({ scripts: { lint: 'true', check: 'true', test: 'true' } }),
				'e2e/suites.json': JSON.stringify({ isolated: [], mapping: [] }),
				'src/people.ts': 'nobody\n',
				...Object.fromEntries(hookFiles.map((file) => [file, readFileSync(file, 'utf8')]))
			},
			root
		);
		for (const file of hookFiles) chmodSync(join(root, file), 0o755);
		git(root, 'config', 'user.name', 'Test');
		git(root, 'config', 'user.email', '1+test@users.noreply.github.com');
		// Committed, so that switching branches keeps the hook executable.
		git(root, 'commit', '--quiet', '-am', 'executable');
		git(dir, 'init', '--quiet', '--bare', 'origin.git');
		// Relative, so that a copy pushes to its own.
		git(root, 'remote', 'add', 'origin', '../origin.git');
		git(root, 'switch', '--quiet', '-c', 'work');
		git(root, 'push', '--quiet', 'origin', 'work');
		git(root, 'config', 'core.hooksPath', '.githooks');
		return dir;
	}

	/** Plain `git`, keeping the clone's own identity, which the hook accepts. */
	const own = (root: string, ...args: string[]) => {
		const run = spawnSync('git', args, { cwd: root, encoding: 'utf8' });
		expect(run.status, run.stderr).toBe(0);
		return run.stdout;
	};
	const commit = (root: string, file: string, content: string) => {
		write(root, file, content);
		own(root, 'add', '-A');
		own(root, 'commit', '--quiet', '-m', 'x');
	};
	/** A commit on a new branch from `work`, leaving `work` checked out. */
	const branch = (root: string, name: string, file: string, content: string) => {
		own(root, 'switch', '--quiet', '-c', name, 'work');
		commit(root, file, content);
		own(root, 'switch', '--quiet', 'work');
	};

	function push(root: string, ...refs: string[]) {
		const run = spawnSync('git', ['push', 'origin', ...refs], {
			cwd: root,
			encoding: 'utf8',
			env: {
				...process.env,
				PATH: `${dirname(process.execPath)}:${process.env.PATH}`,
				WOBBLE_DENYLIST: join(root, '../denylist')
			}
		});
		return { code: run.status, output: run.stdout + run.stderr };
	}

	function expectRefused({ code, output }: ReturnType<typeof push>, finding: string) {
		expect(code, output).not.toBe(0);
		expect(output).toContain(finding);
		expect(output).not.toContain(phone);
		expect(output).not.toContain(email);
	}
	function expectPushed({ code, output }: ReturnType<typeof push>) {
		expect(code, output).toBe(0);
	}

	it('judges a branch that is not checked out', () => {
		const root = clone();
		branch(root, 'other', 'src/people.ts', `${phone}\n`);

		expectRefused(push(root, 'other'), 'src/people.ts: phone');
	});

	it('judges the commit, not an uncommitted edit of it', () => {
		const root = clone();
		commit(root, 'src/people.ts', `${phone}\n`);
		write(root, 'src/people.ts', 'nobody\n');

		expectRefused(push(root, 'work'), 'src/people.ts: phone');
	});

	it('judges a line that a later commit removed', () => {
		const root = clone();
		commit(root, 'src/people.ts', `${email}\n`);
		commit(root, 'src/people.ts', 'nobody\n');

		expectRefused(push(root, 'work:new-branch'), 'src/people.ts: email');
	});

	it('judges every ref of one push', () => {
		const root = clone();
		branch(root, 'clean', 'src/a.ts', 'a\n');
		branch(root, 'dirty', 'src/b.ts', `${phone}\n`);

		expectRefused(push(root, 'clean', 'dirty'), 'src/b.ts: phone');
	});

	it('judges a new name of an unchanged file', () => {
		const root = clone();
		// Outside the guarded directories until it is moved into one.
		commit(root, 'notes/people.txt', `${phone}\n`);
		own(root, 'push', '--quiet', '--no-verify', 'origin', 'work');
		own(root, 'mv', 'notes/people.txt', 'src/moved people.txt');
		own(root, 'commit', '--quiet', '-m', 'x');

		expectRefused(push(root, 'work'), 'src/moved people.txt: phone');
	});

	it('judges what a merge commit adds by itself', () => {
		const root = clone();
		branch(root, 'side', 'src/side.ts', 'side\n');
		commit(root, 'src/main.ts', 'main\n');
		own(root, 'merge', '--quiet', '--no-ff', '--no-commit', 'side');
		commit(root, 'src/people.ts', `${phone}\n`);
		commit(root, 'src/people.ts', 'nobody\n');

		expectRefused(push(root, 'work'), 'src/people.ts: phone');
	});

	it('leaves alone what the remote already has', () => {
		const root = clone();
		commit(root, 'src/people.ts', `${phone}\n`);
		own(root, 'push', '--quiet', '--no-verify', 'origin', 'work');
		commit(root, 'src/other.ts', 'other\n');

		expectPushed(push(root, 'work'));
		expectPushed(push(root, 'work:another'));
	});

	it('lets a deletion through, whatever is checked out', () => {
		const root = clone();
		own(root, 'push', '--quiet', 'origin', 'work:old');
		write(root, 'src/people.ts', `${phone}\n`);

		expectPushed(push(root, ':old'));
	});

	it.each([
		['an old name', 'src/goal.ts', oldName],
		['a settings write outside its suites', 'e2e/x.spec.ts', setting]
	])('judges %s on the pushed tip', (_, file, content) => {
		const root = clone();
		branch(root, 'other', file, `${content}\n`);

		expectRefused(push(root, 'other'), file);
	});

	/** Give the hook a made-up denylist, and expect a push of `work` to be stopped by it. */
	function expectListed(root: string, file: string, ref = 'work') {
		write(root, '../denylist', `${listed}\n`);
		const { code, output } = push(root, ref);
		expect(code, output).not.toBe(0);
		expect(output).toContain(`denylist hit in ${file}`);
		expect(output).not.toContain(listed);
	}

	it('checks the denylist against what a merge commit adds by itself', () => {
		const root = clone();
		branch(root, 'side', 'src/side.ts', 'side\n');
		commit(root, 'src/main.ts', 'main\n');
		own(root, 'merge', '--quiet', '--no-ff', '--no-commit', 'side');
		commit(root, 'src/people.ts', `${listed}\n`);
		commit(root, 'src/people.ts', 'nobody\n');

		expectListed(root, 'src/people.ts');
	});

	it.each(['notes/two words.txt', 'notes/acc\u00e9nt.txt'])(
		'checks the denylist against %s',
		(file) => {
			const root = clone();
			commit(root, file, `${listed}\n`);

			expectListed(root, file);
		}
	);

	it('checks the denylist against the first commit of an unrelated history', () => {
		const root = clone();
		own(root, 'switch', '--quiet', '--orphan', 'fresh');
		write(root, 'notes.txt', `${listed}\n`);
		// The hook and its scripts, which the empty branch no longer tracks.
		own(root, 'checkout', 'work', '--', '.githooks', 'scripts', 'package.json');
		own(root, 'add', '-A');
		own(root, 'commit', '--quiet', '-m', 'x');
		own(root, 'branch', '--quiet', '-f', 'work', 'fresh');
		own(root, 'switch', '--quiet', 'work');

		// A new name on the remote: an unrelated history cannot update the old one.
		expectListed(root, 'notes.txt', 'work:fresh');
	});
});
