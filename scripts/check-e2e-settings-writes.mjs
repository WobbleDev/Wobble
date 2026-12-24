// Usage: node scripts/check-e2e-settings-writes.mjs                      (the checked-out files)
//        node scripts/check-e2e-settings-writes.mjs --commits commit ...  (each commit's tree)
import { readdirSync, readFileSync } from 'node:fs';
import { contents, treeFiles } from './git-content.mjs';

/** A suite glob as a regex over an `e2e/` file name: a leading `**` matches any directory. */
const globToRegExp = (glob) =>
	new RegExp(
		`^${glob
			.replace(/[.+^${}()|[\]\\]/g, '\\$&')
			.replaceAll('**/', '(?:.*/)?')
			.replaceAll('*', '[^/]*')}$`
	);

// Any mention of a settings action counts, so a list, a variable or `addressOf` cannot hide one.
// 'restore' and 'erase' are ordinary words, so they count only as an argument of a helper.
const stateOwning =
	/api\/(settings|restore|erase)|(['"`])(read|save|reset)Settings\2|\b(call|callInPage|onCall|waitForCall|isCall|failNext|addressOf)(<[^(]*>)?\([^'"`]*(['"`]\w+['"`],\s*)*['"`](restore|erase)['"`]/;

let failed = false;
/** Judges the specs directly in `e2e/`, reading files by their name there. */
const check = (names, read, prefix) => {
	// Every suite except `mapping` is isolated, so its specs may write settings. The Playwright
	// config reads the same file, so the two cannot disagree.
	const isolated = Object.entries(JSON.parse(read('suites.json')))
		.filter(([name]) => name !== 'mapping')
		.flatMap(([, specs]) => specs.map(globToRegExp));
	for (const file of names) {
		if (!file.endsWith('.spec.ts') || isolated.some((pattern) => pattern.test(file))) continue;
		// Keep settings, Restore and Erase requests in state-owning suites, whether named as
		// an action of `e2e/calls.ts` or written as an address. Regular specs emulate
		// appearance per page.
		if (stateOwning.test(read(file))) {
			console.error(
				`${prefix}e2e/${file}: settings, Restore and Erase requests belong in isolated suites; use page.emulateMedia for themes or holdRootAppearance from e2e/appearance.ts.`
			);
			failed = true;
		}
	}
};

const args = process.argv.slice(2);
if (args[0] === '--commits') {
	for (const commit of args.slice(1)) {
		const files = new Map(
			treeFiles(commit)
				.filter(({ file }) => file.startsWith('e2e/'))
				.map(({ file, object }) => [file.slice('e2e/'.length), object])
		);
		// Without a suite list there is nothing to judge the specs against.
		if (!files.has('suites.json')) continue;
		const blobs = contents(files.values());
		check(
			[...files.keys()].filter((name) => !name.includes('/')),
			(name) => blobs.get(files.get(name)).toString('utf8'),
			`${commit.slice(0, 10)} `
		);
	}
} else {
	check(readdirSync('e2e'), (name) => readFileSync(`e2e/${name}`, 'utf8'), '');
}
if (failed) process.exitCode = 1;
