#!/usr/bin/env node
// The compiled map engine is committed and CI does not rebuild it. `npm run build:map-wasm`
// records, with `--write`, a hash of the engine's source and of each built file. Without it this
// fails when either side has changed since that build. Uses no npm packages (CI's guards job).
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

const crate = 'crates/wobble-map-engine';
const out = 'src/lib/features/mapping/solver/wasm';
const record = 'build-hashes.json';

const hash = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');
// `tests/` is left out: it is not compiled into the engine.
const sources = [
	`${crate}/Cargo.toml`,
	...readdirSync(`${crate}/src`, { recursive: true })
		.filter((name) => name.endsWith('.rs'))
		.map((name) => `${crate}/src/${name.replaceAll('\\', '/')}`)
];
const built = readdirSync(out)
	.filter((name) => name !== record)
	.map((name) => `${out}/${name}`);
const now = Object.fromEntries([...sources, ...built].sort().map((path) => [path, hash(path)]));

if (process.argv.includes('--write')) {
	writeFileSync(join(out, record), JSON.stringify(now, null, '\t') + '\n');
} else {
	const then = JSON.parse(readFileSync(join(out, record), 'utf8'));
	const changed = [...new Set([...Object.keys(then), ...Object.keys(now)])].filter(
		(path) => then[path] !== now[path]
	);
	if (changed.length) {
		console.error(
			`The committed map engine does not match its source. Changed since it was built:\n` +
				changed.map((path) => `  ${path}`).join('\n') +
				`\nRun \`npm run build:map-wasm\` and commit ${out}.`
		);
		process.exit(1);
	}
}
