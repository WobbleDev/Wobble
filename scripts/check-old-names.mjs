#!/usr/bin/env node
// The old-name guard for the committee-goal / abbreviation renames. Once a rename has been
// contracted, its old names may appear only where they are history: the retained migration
// steps, the tests that exercise them, and the one handler check that refuses the retired wire
// name. Anywhere else a match fails the build, so an old name cannot creep back in.
// Prints file paths and counts only.
// Usage: node scripts/check-old-names.mjs                      (the checked-out files)
//        node scripts/check-old-names.mjs --commits commit ...  (each commit's whole tree)
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { contents, treeFiles } from './git-content.mjs';

/** Names that were contracted away. */
const OLD_NAMES =
	/committee_target|committeeTarget|short_form|shortForm|short-form|ShortForm|SHORT_FORM/;

/** The places where an old name is allowed. Keep this list short. */
const ALLOWED = new Set([
	// The 400 for a request that still carries the retired wire name, and its tests.
	'crates/wobble-core/src/handlers/worksite.rs',
	'crates/wobble-core/src/handlers/worksite_tests.rs',
	// Tests that check the retired wire names are refused.
	'crates/wobble-core/tests/core/abbreviations.rs',
	// This guard.
	'scripts/check-old-names.mjs'
]);

const offenders = [];
/** The retained v12/v20 database fixtures are historical by definition. */
const exempt = (file) => ALLOWED.has(file) || file.endsWith('.sqlite');
const scan = (file, name, text) => {
	// The v23 migration's recorded name is part of the `schema_migrations` history.
	const body = text.replace(/(['"])short-forms\1/g, '');
	if (exempt(file) || !OLD_NAMES.test(body)) return;
	const count = body.split('\n').filter((line) => OLD_NAMES.test(line)).length;
	offenders.push(`${name}: ${count} line(s)`);
};

const args = process.argv.slice(2);
let scanned = 0;
if (args[0] === '--commits') {
	for (const commit of args.slice(1)) {
		const files = treeFiles(commit);
		const blobs = contents(files.map(({ object }) => object));
		for (const { file, object } of files) {
			scan(file, `${commit.slice(0, 10)} ${file}`, blobs.get(object).toString('utf8'));
		}
		scanned += files.length;
	}
} else {
	const files = execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' })
		.split('\0')
		.filter(Boolean);
	for (const file of files) {
		let text;
		try {
			text = readFileSync(file, 'utf8');
		} catch {
			continue;
		}
		scan(file, file, text);
	}
	scanned = files.length;
}

if (offenders.length > 0) {
	console.error('old-names: a contracted name is still in use outside the allowed history:');
	for (const offender of offenders) console.error(`  ${offender}`);
	process.exit(1);
}
console.log(`old-names: clean (${scanned} files scanned)`);
