// The job counts that `test:rust` and the other scripts hand to Cargo.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, symlinkSync } from 'node:fs';
import { availableParallelism, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { describe, expect, it } from 'vitest';
import { machine, rustJobs } from './rust-jobs.mjs';

const GB = 2 ** 30;
const counts = (build: number, test: number) => ({
	CARGO_BUILD_JOBS: String(build),
	RUST_TEST_THREADS: String(test)
});

describe('rustJobs', () => {
	it('builds one at a time on an 8 GB Mac, and still tests four at a time', () => {
		expect(rustJobs({ cores: 8, memory: 8 * GB })).toEqual(counts(1, 4));
	});

	it('builds side by side from 12 GB up', () => {
		expect(rustJobs({ cores: 4, memory: 16 * GB })).toEqual(counts(4, 4));
		expect(rustJobs({ cores: 4, memory: 12 * GB })).toEqual(counts(4, 4));
		expect(rustJobs({ cores: 4, memory: 12 * GB - 1 })).toEqual(counts(1, 4));
	});

	it('never passes the core count, or four', () => {
		expect(rustJobs({ cores: 2, memory: 64 * GB })).toEqual(counts(2, 2));
		expect(rustJobs({ cores: 32, memory: 64 * GB })).toEqual(counts(4, 4));
	});

	it('is careful when the memory cannot be read', () => {
		expect(rustJobs({ cores: 8, memory: 0 })).toEqual(counts(1, 4));
		expect(rustJobs({ cores: 8, memory: NaN })).toEqual(counts(1, 4));
	});

	it('keeps each value the environment already sets', () => {
		const small = { cores: 8, memory: 8 * GB };
		expect(rustJobs(small, { CARGO_BUILD_JOBS: '8' })).toEqual(counts(8, 4));
		expect(rustJobs(small, { RUST_TEST_THREADS: '1' })).toEqual(counts(1, 1));
		expect(rustJobs(small, { CARGO_BUILD_JOBS: '', RUST_TEST_THREADS: '' })).toEqual(counts(1, 4));
	});
});

describe('the rust-jobs command', () => {
	const run = (script: string, set: NodeJS.ProcessEnv) => {
		const env = { ...process.env, CARGO_BUILD_JOBS: '', RUST_TEST_THREADS: '', ...set };
		return spawnSync(process.execPath, [script], { env, encoding: 'utf8' }).stdout;
	};
	const line = (set: NodeJS.ProcessEnv = {}) =>
		Object.entries(rustJobs(machine(), set))
			.map(([name, value]) => `${name}=${value}`)
			.join(' ') + '\n';

	it('prints this machine as words that `export` takes', () => {
		expect(run(resolve('scripts/rust-jobs.mjs'), {})).toBe(line());
		expect(machine().cores).toBe(availableParallelism());
	});

	// Printing nothing would leave Cargo on every core.
	it('prints the same through a linked folder', () => {
		const folder = mkdtempSync(join(tmpdir(), 'rust-jobs-'));
		try {
			symlinkSync(resolve('scripts'), join(folder, 'linked'));
			const set = { CARGO_BUILD_JOBS: '2', RUST_TEST_THREADS: '3' };
			expect(run(join(folder, 'linked', 'rust-jobs.mjs'), set)).toBe(line(set));
		} finally {
			rmSync(folder, { recursive: true, force: true });
		}
	});
});
