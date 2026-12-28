import { expect, type APIRequest } from '@playwright/test';
import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { rmSync } from 'node:fs';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { activeWorksiteHeaderName, shimDatabaseHeaderName } from './api.ts';
import { TEST_PASSPHRASE } from './fixtures.ts';
import type { Scenario } from './scenarios/workers-filtered.ts';
import { call } from './calls.ts';

/** A scenario that needs the real core: it runs on its own shim and temporary database. */
export type CoreScenario = Scenario & {
	/** What this screen needs set for the shim, beyond where to listen and store. */
	shimEnv: Record<string, string>;
};

/**
 * Own the PID, database and port; a lifecycle test never stops the suite's server. With
 * `WOBBLE_DB_PATH: ':memory:'` in `env` there is no file to unlock, and `headers` must go
 * with every request.
 */
export async function ownedShim(
	requests: APIRequest,
	legacyFixture?: string,
	env: Record<string, string> = {}
) {
	const directory = await mkdtemp(join(tmpdir(), 'wobble-boot-'));
	const inMemory = env.WOBBLE_DB_PATH === ':memory:';
	const database = inMemory ? ':memory:' : join(directory, 'owned.sqlite');
	const headers: Record<string, string> = inMemory ? { [shimDatabaseHeaderName]: 'owned' } : {};
	if (legacyFixture) {
		// A plaintext database from before encryption, built from its SQL dump.
		// Imported here: Node 22 warns on every load of `node:sqlite`.
		const { DatabaseSync } = await import('node:sqlite');
		const legacy = new DatabaseSync(database, { enableForeignKeyConstraints: false });
		legacy.exec(await readFile(legacyFixture, 'utf8'));
		legacy.close();
	}
	// The port AND the request context are allocated per start: a restarted server
	// on the same port can inherit the browser's pooled keep-alive sockets, and one
	// wedged pooled connection stalls a single asset fetch past every timeout while
	// the server itself is healthy (ERR_CONNECTION_RESET on exactly one chunk, app
	// never hydrates). A fresh port per start keeps pooled sockets bound to a dead
	// server unreachable, so the browser always opens new connections.
	let port = 0;
	let url = '';
	let request = await requests.newContext();
	const connect = async (extra: Record<string, string> = {}) => {
		await request.dispose();
		request = await requests.newContext({
			baseURL: url,
			extraHTTPHeaders: { ...headers, ...extra }
		});
	};
	async function reserve() {
		const reservation = createServer();
		await new Promise<void>((done, reject) => {
			reservation.once('error', reject);
			reservation.listen(0, '127.0.0.1', done);
		});
		const address = reservation.address();
		if (!address || typeof address === 'string')
			throw new Error('No owned test port was allocated.');
		port = address.port;
		await new Promise<void>((done, reject) =>
			reservation.close((error) => (error ? reject(error) : done()))
		);
		url = 'http://127.0.0.1:' + port;
		await connect();
	}
	await reserve();
	const binary =
		process.env.WOBBLE_E2E_SHIM ??
		resolve(process.env.CARGO_TARGET_DIR ?? 'target', 'debug/wobble-dev-shim');
	let child: ChildProcess | undefined;
	async function start() {
		await reserve();
		let listening = false;
		let failed = false;
		let readiness = '';
		child = spawn(binary, [], {
			env: {
				...process.env,
				...env,
				WOBBLE_DB_PATH: database,
				WOBBLE_LOG_DIR: `${database}-logs`,
				WOBBLE_SHIM_PORT: String(port),
				WOBBLE_STATIC_DIR: resolve('build')
			},
			stdio: ['ignore', 'ignore', 'pipe']
		});
		child.once('error', () => {
			failed = true;
		});
		child.stderr?.on('data', (chunk: Buffer) => {
			readiness = (readiness + chunk.toString()).slice(-1024);
			if (readiness.includes(`listening on ${url}`)) listening = true;
		});
		await expect
			.poll(() => !failed && child?.exitCode === null && listening, {
				message: 'the owned shim binds its allocated port'
			})
			.toBe(true);
		const booted = async () => (await call(request, 'bootStatus')).status();
		await expect.poll(booted, { timeout: 15_000 }).toBe(200);
	}
	async function stop() {
		const running = child;
		child = undefined;
		if (!running?.pid || running.exitCode !== null || running.signalCode !== null) return;
		const finished = once(running, 'exit');
		const deadline = setTimeout(() => running.kill('SIGKILL'), 5000);
		running.kill('SIGTERM');
		try {
			await finished;
		} finally {
			clearTimeout(deadline);
		}
	}
	/** Creates the passphrase and first Worksite; later requests name that Worksite. */
	async function createWorksite() {
		if (!inMemory) {
			const booted = await call(request, 'createData', {
				passphrase: TEST_PASSPHRASE,
				confirm: TEST_PASSPHRASE
			});
			expect(booted.status(), await booted.text()).toBe(200);
		}
		const created = await call(request, 'createWorksite');
		expect(created.ok(), await created.text()).toBeTruthy();
		const { worksite } = (await created.json()) as { worksite: { id: string } };
		await connect({ [activeWorksiteHeaderName]: worksite.id });
		return worksite;
	}
	return {
		get url() {
			return url;
		},
		directory,
		database,
		headers,
		/** The running shim's process id. */
		get pid() {
			return child?.pid;
		},
		get request() {
			return request;
		},
		start,
		stop,
		createWorksite,
		async dispose() {
			await stop();
			await request.dispose();
			await rm(directory, { recursive: true, force: true });
		},
		/** `dispose()` without waiting, for a process that is already exiting. */
		disposeSync() {
			child?.kill('SIGKILL');
			rmSync(directory, { recursive: true, force: true, maxRetries: 3 });
		}
	};
}
