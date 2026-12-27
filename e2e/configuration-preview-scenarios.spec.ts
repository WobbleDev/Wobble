import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { expect, test } from './fixtures.ts';
import { scenario as hierarchy } from './scenarios/configuration-hierarchy.ts';
import { scenario as syncReview } from './scenarios/sync-review.ts';
import { openScenario } from '../scripts/preview-scenario.ts';
import { callInPage } from './calls.ts';

/**
 * The preview scenarios that run on a real core, each on a throwaway shim of its own. The
 * others are covered in workers-table-order.spec.ts.
 */

// Each test starts its own Vite server and shims, so they take turns.
test.describe.configure({ mode: 'serial', timeout: 150_000 });

const args = (name: string, ...rest: string[]) => [
	'scripts/preview-scenario.ts',
	name,
	'--check',
	...rest
];

const preview = (argv: string[], env: Record<string, string> = {}) =>
	spawnSync(process.execPath, argv, {
		encoding: 'utf8',
		timeout: 120_000,
		env: { ...process.env, ...env }
	});

const running = (pid: number) => {
	try {
		process.kill(pid, 0);
		return true;
	} catch {
		return false;
	}
};

type Workers = { workers: { name: string }[] };

for (const name of ['configuration-hierarchy', 'sync-review', 'settings-preferences']) {
	test(`${name} passes --check, plain and with every screen option`, () => {
		// At 125% text size, configuration-hierarchy's list-and-detail auto-expand threshold
		// (672px column) sits just above 1024px once the rem-scaled sidebar widens, so test
		// its enlarged-text profile at 1280x800 while keeping 1024x640 for the other screens.
		const viewport = name === 'configuration-hierarchy' ? '1280x800' : '1024x640';
		const options = [
			'--density=compact',
			'--language=es-419',
			'--theme=dark',
			'--reduced-motion=reduce',
			'--text-size=125',
			'--increase-contrast=true',
			`--viewport=${viewport}`
		];
		for (const extra of [[], options]) {
			const run = preview(args(name, ...extra));
			expect(run.status, run.stderr).toBe(0);
		}
	});
}

test('rejects invalid --text-size and --increase-contrast values before launching the shim', () => {
	for (const bad of ['--text-size=999', '--increase-contrast=maybe']) {
		const run = preview(args('settings-preferences', bad));
		expect(run.status).toBe(1);
		expect(run.stdout).not.toContain('Real core at');
	}
});

test('refuses to start when WOBBLE_DB_PATH names an existing database, and leaves it alone', async () => {
	const directory = await mkdtemp(join(tmpdir(), 'wobble-kept-'));
	const database = join(directory, 'kept.sqlite');
	try {
		await writeFile(database, 'not to be opened');
		const run = preview(args('sync-review'), { WOBBLE_DB_PATH: database });
		expect(run.status).toBe(1);
		expect(run.stderr).toContain('names an existing database');
		expect(run.stdout).not.toContain('Real core at');
		expect(await readFile(database, 'utf8')).toBe('not to be opened');
	} finally {
		await rm(directory, { recursive: true, force: true });
	}
});

test('two previews run at once on their own database and port, and stopping removes both', async () => {
	const [first, second] = await Promise.all([
		openScenario(hierarchy, { headless: true }),
		openScenario(syncReview, { headless: true })
	]);
	const cores = [first.core()!, second.core()!];
	try {
		await Promise.all([first.open(), second.open()]);
		expect(cores[0].url).not.toBe(cores[1].url);
		expect(cores[0].database).not.toBe(cores[1].database);
		for (const core of cores) {
			expect(existsSync(core.database)).toBe(true);
			expect(running(core.pid)).toBe(true);
		}
		const names = async (opened: typeof first) =>
			((await opened.dataset()) as Workers).workers.map((worker) => worker.name).sort();
		expect(await names(first)).toEqual(['Deep Holder', 'Night Holder']);
		expect(await names(second)).toEqual(['Private edit', 'Sample Worker One', 'Sample Worker Two']);
	} finally {
		await first.close();
		await second.close();
	}
	for (const core of cores) {
		expect(running(core.pid)).toBe(false);
		expect(existsSync(core.directory)).toBe(false);
	}
});

test('a reset moves the open page to a fresh shim and removes the old one', async () => {
	const opened = await openScenario(syncReview, { headless: true });
	try {
		await opened.open();
		const before = opened.core()!;
		const added = await callInPage(opened.page, 'createWorker', { name: 'Added by hand' });
		expect(added.status).toBe(201);

		await opened.reset();
		const after = opened.core()!;
		expect(after.database).not.toBe(before.database);
		expect(running(before.pid)).toBe(false);
		expect(existsSync(before.directory)).toBe(false);
		// Asked through the page, so it is the new shim that answers there.
		const { workers } = (await callInPage<Workers>(opened.page, 'loadDataset')).body;
		expect(workers.map((worker) => worker.name)).not.toContain('Added by hand');
		expect(workers).toHaveLength(3);
	} finally {
		await opened.close();
	}
});

test('Ctrl+C stops the shim and removes its temporary folder', async () => {
	const child = spawn(process.execPath, args('configuration-hierarchy'), {
		stdio: ['ignore', 'pipe', 'pipe']
	});
	const exited = once(child, 'exit');
	try {
		let output = '';
		child.stdout.on('data', (chunk: Buffer) => (output += chunk.toString()));
		child.stderr.resume();
		const started = /process (\d+), temporary database (\S+)/;
		await expect.poll(() => started.test(output), { timeout: 60_000 }).toBe(true);
		const [, pid, database] = started.exec(output)!;
		expect(existsSync(database!)).toBe(true);

		child.kill('SIGINT');
		const [code] = await exited;
		expect(code).toBe(130);
		await expect.poll(() => running(Number(pid))).toBe(false);
		expect(existsSync(dirname(database!))).toBe(false);
	} finally {
		child.kill('SIGKILL');
	}
});

test('re-seeding sync-review (#sync) with a new preference tuple updates document attributes cleanly', async () => {
	const opened = await openScenario(syncReview, {
		headless: true,
		density: 'standard',
		language: 'en',
		theme: 'light',
		textSize: '100',
		increaseContrast: false
	});
	try {
		await opened.open();
		expect(
			await opened.page.evaluate(() => ({
				density: document.documentElement.dataset.density,
				theme: document.documentElement.dataset.theme,
				textSize: document.documentElement.dataset.textSize,
				contrast: document.documentElement.dataset.contrast ?? null,
				lang: document.documentElement.lang
			}))
		).toEqual({
			density: 'standard',
			theme: 'light',
			textSize: '100',
			contrast: null,
			lang: 'en'
		});

		await opened.reset({
			density: 'comfortable',
			language: 'es-419',
			theme: 'dark',
			reducedMotion: 'reduce',
			textSize: '150',
			increaseContrast: true
		});
		expect(
			await opened.page.evaluate(() => ({
				density: document.documentElement.dataset.density,
				theme: document.documentElement.dataset.theme,
				dark: document.documentElement.classList.contains('dark'),
				motion: document.documentElement.dataset.motion,
				textSize: document.documentElement.dataset.textSize,
				contrast: document.documentElement.dataset.contrast ?? null,
				lang: document.documentElement.lang
			}))
		).toEqual({
			density: 'comfortable',
			theme: 'dark',
			dark: true,
			motion: 'reduce',
			textSize: '150',
			contrast: 'on',
			lang: 'es-419'
		});
	} finally {
		await opened.close();
	}
});
