// `npm run context -- <name>`: where to start on a change. The entries are in
// context-entries.ts; the areas come from the routing `npm run verify` uses.
// Needs a Node that strips TypeScript types (22.18+ or 24), like verify.mjs.
import { readFileSync } from 'node:fs';
import { uiSpecs } from '../e2e/ui-specs.ts';
import { entries } from './context-entries.ts';
import { routeChanges } from './verify-routing.ts';

const [name, ...rest] = process.argv.slice(2);
const names = Object.keys(entries);

if (!names.includes(name) || rest.length > 0) {
	console.error(`Usage: npm run context -- <name>\nAvailable names: ${names.join(', ')}`);
	process.exit(1);
}

const entry = entries[name];
const readJson = (file: string) =>
	JSON.parse(readFileSync(new URL(`../${file}`, import.meta.url), 'utf8'));
const selection = routeChanges(
	entry.owners.map((owner) => owner.file),
	{ areas: readJson('e2e/areas.json'), suites: readJson('e2e/suites.json'), uiSpecs }
);
const also = [
	...selection.isolatedSuites.map((suite) => `the ${suite} suite`),
	...(selection.ui ? ['the ui suite'] : []),
	...(selection.rust ? ['the Rust checks'] : [])
];

console.log(
	[
		`Where to start: ${name}`,
		'',
		'Owners',
		...entry.owners.map((owner) => `  ${owner.part}: ${owner.symbol} in ${owner.file}`),
		'',
		`Screens: ${entry.screens.join(', ')}`,
		'',
		'Rules',
		...entry.rules.map((rule) => `  ${rule.rule}: ${rule.test}`),
		'',
		'Test commands',
		...entry.tests.map((command) => `  ${command}`),
		`Areas \`npm run verify\` selects: ${selection.areas.join(', ') || 'none'}` +
			(also.length > 0 ? ` (plus ${also.join(' and ')})` : ''),
		'',
		'Next: run the focused tests, make the change, then run `npm run verify`.'
	].join('\n')
);
