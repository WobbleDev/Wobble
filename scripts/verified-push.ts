// Exits 0 when `npm run verify` already passed lint, check and the unit tests on exactly the files
// of every commit being pushed, so .githooks/pre-push can leave them out. Anything else, a damaged
// record or a crash included, exits non-zero and the hook runs them.
// Usage: node scripts/verified-push.ts <commit> [<commit> ...]
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { installedModules, pushProof, type VerifyRecord } from './verify-record.ts';

const evidence = join('test-results', 'verify');
const records = readdirSync(evidence)
	.filter((name) => name.endsWith('.json'))
	.map((name) => JSON.parse(readFileSync(join(evidence, name), 'utf8')) as VerifyRecord);
const modules = installedModules('.');
const proofs = process.argv.slice(2).map((commit) => {
	// A replacement ref would show another tree than the one that gets pushed.
	const run = spawnSync('git', ['rev-parse', '--verify', `${commit}^{tree}`], {
		encoding: 'utf8',
		env: { ...process.env, GIT_NO_REPLACE_OBJECTS: '1' }
	});
	if (run.status !== 0) return undefined;
	return pushProof(records, run.stdout.trim(), process.version, modules);
});
const proven = proofs.filter((proof) => proof !== undefined);
if (proofs.length === 0 || proven.length !== proofs.length) process.exit(1);

console.log(
	`pre-push: lint, check and test passed on exactly these files (${proven[0].startedAt}); not repeated.`
);
for (const { verdict, firstFailure } of proven) {
	if (verdict === 'failed') {
		console.log(`pre-push: that run went on to fail at ${firstFailure?.check}.`);
	}
}
