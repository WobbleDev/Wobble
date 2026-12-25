// Throwaway Git repositories, and verify.mjs runs in them, for the specs of the verify scripts.
import { spawn, spawnSync, type ChildProcess } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { afterAll, afterEach, beforeAll, expect, vi } from 'vitest';

const verify = resolve('scripts/verify.mjs');
const temps: string[] = [];
export const running: ChildProcess[] = [];

/** Call once in a spec file: keeps a hook's Git settings out, and removes what the tests made. */
export function useThrowawayRepositories() {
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
		// Many folders, and a busy computer needs more than the usual 10 s.
	}, 60_000);
}

export const temporary = () => {
	const dir = mkdtempSync(join(tmpdir(), 'wobble-verify-spec-'));
	temps.push(dir);
	return dir;
};

export const git = (root: string, ...args: string[]) => {
	const identity = ['-c', 'user.name=Test', '-c', 'user.email=test@example.test'];
	const run = spawnSync('git', [...identity, ...args], { cwd: root, encoding: 'utf8' });
	expect(run.status, run.stderr).toBe(0);
	return run.stdout;
};

export const write = (root: string, file: string, content: string) => {
	mkdirSync(dirname(join(root, file)), { recursive: true });
	writeFileSync(join(root, file), content);
};

/** A committed repository holding `files`. */
export function repository(files: Record<string, string> = {}, root = temporary()) {
	git(root, 'init', '--quiet');
	// A commit starts it in the background, where its lock file comes and goes during a copy.
	git(root, 'config', 'maintenance.auto', 'false');
	const all = { '.gitignore': 'ignored/\ntest-results/\n', 'tracked.txt': 'one\n', ...files };
	for (const [file, content] of Object.entries(all)) write(root, file, content);
	git(root, 'add', '-A');
	git(root, 'commit', '--quiet', '-m', 'start');
	git(root, 'update-ref', 'refs/remotes/origin/main', 'HEAD');
	return root;
}

// A process nothing has reaped yet (state Z) has stopped.
export const alive = (pid: number) =>
	/^[^Z]/.test(spawnSync('ps', ['-o', 'stat=', '-p', String(pid)], { encoding: 'utf8' }).stdout);

/** The held check and its child, which are in a group of their own. */
export const held = (root: string) =>
	existsSync(join(root, 'ignored/pids'))
		? readFileSync(join(root, 'ignored/pids'), 'utf8').split(' ').map(Number)
		: [];

/** Start verify in `root`, with a lock of its own and none of the caller's settings. */
export function start(
	root: string,
	args: string[] = [],
	env: Record<string, string> = {},
	lock?: string
) {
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
