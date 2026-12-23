// How much of Cargo's work may run at once on this machine. Run as a command, it prints
// `CARGO_BUILD_JOBS=n RUST_TEST_THREADS=n`; a value already set in the environment wins.
import { realpathSync } from 'node:fs';
import { availableParallelism, totalmem } from 'node:os';
import { fileURLToPath } from 'node:url';

/**
 * Linking several test programs at once takes about 6 GB; running their tests takes almost none.
 * So only the build jobs depend on memory, and a memory that cannot be read counts as small.
 * @param {{ cores: number, memory: number }} machine `memory` in bytes, 0 if unknown
 * @param {NodeJS.ProcessEnv} [env]
 */
export function rustJobs({ cores, memory }, env = {}) {
	const most = Math.min(cores, 4);
	return {
		CARGO_BUILD_JOBS: env.CARGO_BUILD_JOBS || String(memory >= 12 * 2 ** 30 ? most : 1),
		RUST_TEST_THREADS: env.RUST_TEST_THREADS || String(most)
	};
}

/** This machine, or the container's share of it. */
export const machine = () => ({
	cores: availableParallelism(),
	memory: Math.min(totalmem(), process.constrainedMemory() || Infinity)
});

// Real paths on both sides: through a linked folder a plain comparison fails, nothing is
// printed, and Cargo then uses every core.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
	const jobs = Object.entries(rustJobs(machine(), process.env));
	console.log(jobs.map(([name, value]) => `${name}=${value}`).join(' '));
}
