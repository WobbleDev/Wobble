import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { entries, type ContextEntry } from './context-entries.ts';

const npmScripts: Record<string, string> = JSON.parse(readFileSync('package.json', 'utf8')).scripts;

/** Everything an entry names that the checkout no longer has. */
function problemsIn(entry: ContextEntry): string[] {
	const problems: string[] = [];
	for (const { file, symbol } of entry.owners) {
		if (!existsSync(file)) problems.push(`no file ${file}`);
		else if (!new RegExp(`\\b${symbol}\\b`).test(readFileSync(file, 'utf8'))) {
			problems.push(`no symbol ${symbol} in ${file}`);
		}
	}
	for (const command of entry.tests) {
		const script = /^npm run (\S+)/.exec(command)?.[1];
		if (script && !Object.hasOwn(npmScripts, script)) problems.push(`no npm script ${script}`);
	}
	const testFiles = [
		...entry.rules.map((rule) => rule.test),
		...entry.tests.flatMap((command) => command.split(' ').filter((word) => word.includes('/')))
	];
	for (const file of testFiles) {
		if (!existsSync(file)) problems.push(`no test file ${file}`);
	}
	return problems;
}

const context = (...args: string[]) =>
	spawnSync(process.execPath, ['scripts/context.ts', ...args], { encoding: 'utf8' });

describe('context entries', () => {
	it.each(Object.entries(entries))('%s names only things that exist', (_name, entry) => {
		expect(problemsIn(entry)).toEqual([]);
	});

	const real = entries['workers.assessment'];
	const [owner] = real.owners;

	it.each<[string, Partial<ContextEntry>, string]>([
		['path', { owners: [{ ...owner, file: 'src/lib/made-up.ts' }] }, 'no file src/lib/made-up.ts'],
		[
			'symbol',
			{ owners: [{ ...owner, symbol: 'madeUpSymbol' }] },
			`no symbol madeUpSymbol in ${owner.file}`
		],
		['script', { tests: ['npm run made-up -- --run'] }, 'no npm script made-up'],
		[
			'rule test file',
			{ rules: [{ rule: 'x', test: 'e2e/made-up.spec.ts' }] },
			'no test file e2e/made-up.spec.ts'
		],
		[
			'test file in a command',
			{ tests: ['npm run test:unit -- --run src/made-up.spec.ts'] },
			'no test file src/made-up.spec.ts'
		]
	])('fails a made-up %s', (_what, change, problem) => {
		expect(problemsIn({ ...real, ...change })).toEqual([problem]);
	});
});

describe('npm run context', () => {
	it('prints the five parts of an entry in order, within 45 lines', () => {
		const { status, stdout } = context('workers.assessment');
		expect(status).toBe(0);
		const lines = stdout.trimEnd().split('\n');
		// npm adds four lines of its own above the script's output.
		expect(lines.length + 4).toBeLessThanOrEqual(45);
		const parts = ['Owners', 'Screens:', 'Rules', 'Test commands', 'Next:'];
		const at = parts.map((part) => lines.findIndex((line) => line.startsWith(part)));
		expect(at).not.toContain(-1);
		expect(at).toEqual([...at].sort((a, b) => a - b));
	});

	it('says which rule specs `verify` skips for a change to the owners', () => {
		const { stdout } = context('workers.assessment');
		const skipped = stdout.split('\n').filter((line) => line.startsWith('It skips '));
		expect(skipped).toEqual([
			expect.stringContaining('e2e/operation-feedback.spec.ts (persistence area)')
		]);
	});

	it.each<[string, string[]]>([
		['no name', []],
		['an unknown name', ['workers.made-up']],
		['an inherited property name', ['toString']],
		['a second argument', ['workers.assessment', 'extra']]
	])('lists the names and exits 1 for %s', (_what, args) => {
		const { status, stderr } = context(...args);
		expect(status).toBe(1);
		expect(stderr).toContain('workers.assessment');
	});
});
