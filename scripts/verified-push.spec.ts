// Which pushes leave out the checks: the real pre-push hook and its scripts in a throwaway
// repository, pushing to a bare one. The npm checks are stand-ins that note that they ran.
import { spawnSync } from 'node:child_process';
import {
	chmodSync,
	cpSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	renameSync,
	rmSync,
	writeFileSync
} from 'node:fs';
import { dirname, join } from 'node:path';
import { describe, expect, it } from 'vitest';
import type { VerifyRecord } from './verify-record.ts';
import {
	git,
	repository,
	start,
	temporary,
	useThrowawayRepositories,
	write
} from './verify-test-repo.ts';

useThrowawayRepositories();

const pause = () => new Promise((done) => setTimeout(done, 50));

describe('a push', { timeout: 60_000 }, () => {
	const hookFiles = [
		'.githooks/pre-push',
		...[
			'check-commit-identity.sh',
			'check-pushed-leaks.sh',
			'check-pushed-denylist.mjs',
			'check-e2e-settings-writes.mjs',
			'check-fixture-pii.mjs',
			'check-old-names.mjs',
			'git-content.mjs',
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

	/** A copy of `built`, the repository and the bare one it pushes to. */
	const copy = (built: string) => {
		const dir = temporary();
		cpSync(built, dir, { recursive: true, preserveTimestamps: true });
		return join(dir, 'work');
	};

	// Building one takes many Git commands, so each is built once and copied.
	let cloned: string | undefined;
	const clone = () => copy((cloned ??= build()));

	/** The folder holding a new repository and the bare one it pushes to. */
	function build() {
		const dir = temporary();
		const root = join(dir, 'work');
		mkdirSync(root);
		repository(
			{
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
			},
			root
		);
		for (const file of hookFiles) chmodSync(join(root, file), 0o755);
		write(root, 'node_modules/.package-lock.json', 'installed');
		write(root, 'ignored/ran', '');
		write(root, 'ignored/denylist', 'nothing here\n');
		git(dir, 'init', '--quiet', '--bare', 'origin.git');
		// Relative, so that a copy pushes to its own.
		git(root, 'remote', 'add', 'origin', '../origin.git');
		git(root, 'config', 'core.hooksPath', '.githooks');
		git(root, 'config', 'user.name', 'Test');
		git(root, 'config', 'user.email', '1+test@users.noreply.github.com');
		git(root, 'switch', '--quiet', '-c', 'work');
		change(root, 'first\n');
		return dir;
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
	let checked: string | undefined;
	async function proven() {
		if (!checked) {
			const root = clone();
			change(root, 'two\n');
			await verified(root);
			checked = dirname(root);
		}
		return copy(checked);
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
		expectAll(push(root, ['HEAD~1', 'HEAD']));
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
		const refused = push(root);
		expect(refused.code).not.toBe(0);
		expect(refused.output).toContain('not a GitHub noreply address');

		amend(root, '--reset-author');
		write(root, 'ignored/denylist', 'two\n');
		const { code, output } = push(root);
		expect(code).not.toBe(0);
		expect(output).toContain('denylist hit');
	});
});
