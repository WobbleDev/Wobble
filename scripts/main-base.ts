// What `verify` and `handoff` compare the working copy with: where it leaves GitHub's `main`.
// Never the local `main`, which can be old, or can already hold the work to be compared.
import { spawnSync } from 'node:child_process';

export const mainRef = 'origin/main';

/** The commit where HEAD leaves `origin/main`, or `null` without the ref or a common commit. */
export function mainBase(): string | null {
	const run = spawnSync('git', ['merge-base', 'HEAD', mainRef], { encoding: 'utf8' });
	return run.status === 0 ? run.stdout.trim() : null;
}
