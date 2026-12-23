// What `WOBBLE_E2E_AREA` really selects, asked of Playwright itself with `--list` (no browser,
// no server): the per-area runs of a suite must add up to its full run.
import { execFile } from 'node:child_process';
import { mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { promisify } from 'node:util';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { uiSpecs } from '../e2e/ui-specs.ts';
import {
	areasOfSpec,
	browserParts,
	compareAreaListings,
	fullSelection,
	selectionPart,
	globToRegExp,
	type ListedTest,
	type RouteInput,
	type SuiteFiles
} from './verify-routing.ts';

const readJson = (file: string) => JSON.parse(readFileSync(file, 'utf8'));
const areas: Record<string, string[]> = readJson('e2e/areas.json');
const suites: Record<string, string[]> = readJson('e2e/suites.json');
const specFiles = readdirSync('e2e').filter((file) => file.endsWith('.spec.ts'));
const outputDir = mkdtempSync(join(tmpdir(), 'wobble-e2e-list-'));

interface ReportSuite {
	title: string;
	specs?: { title: string; file: string; tests: { projectName: string }[] }[];
	suites?: ReportSuite[];
}

const testsOf = (suite: ReportSuite, titles: string[]): ListedTest[] => [
	...(suite.specs ?? []).flatMap((spec) =>
		spec.tests.map((test) => ({
			project: test.projectName,
			file: spec.file,
			title: [...titles, spec.title].join(' › ')
		}))
	),
	...(suite.suites ?? []).flatMap((child) => testsOf(child, [...titles, child.title]))
];

let listings = 0;
async function list(env: Record<string, string>): Promise<ListedTest[]> {
	const report = join(outputDir, `${listings++}.json`);
	// A caller's own suite, area, grep or WebKit switches must not change what is listed.
	const inherited = Object.entries(process.env).filter(([name]) => !name.startsWith('WOBBLE_E2E_'));
	await promisify(execFile)(
		'npx',
		['playwright', 'test', '--list', '--pass-with-no-tests', '--reporter=json'],
		{ env: { ...Object.fromEntries(inherited), ...env, PLAYWRIGHT_JSON_OUTPUT_NAME: report } }
	);
	// The top-level suites are the files; their titles are not part of a test's title.
	return (readJson(report).suites as ReportSuite[]).flatMap((file) => testsOf(file, []));
}

const config: RouteInput = { areas, suites, uiSpecs, specFiles, smokeSpecs: [] };
const nothing = {
	rust: false,
	areas: [],
	isolatedSuites: [],
	ui: false,
	smoke: false,
	files: {},
	smokeFiles: {},
	reasons: []
};
// The widest CI run: the full merge set of a change that also selects every isolated spec.
const merge = fullSelection(
	{ ...nothing, files: { isolated: specFiles.filter((file) => globs('isolated', file)) } },
	config
);
function globs(suite: string, file: string) {
	return suites[suite].some((glob) => globToRegExp(glob).test(file));
}
const parts = browserParts.map(
	(part) => selectionPart(merge, part, config, () => 1).files as SuiteFiles
);

const variants = {
	ui: { WOBBLE_E2E_SUITE: 'ui' },
	regular: { WOBBLE_E2E_SUITE: 'regular' },
	'regular with WebKit': { WOBBLE_E2E_SUITE: 'regular', WOBBLE_E2E_WEBKIT: '1' }
};
const full: Record<string, ListedTest[]> = {};
const byArea: Record<string, Record<string, ListedTest[]>> = {};
const inParts: Record<string, ListedTest[]> = {};
const whole: Record<string, { plain: ListedTest[]; narrowed: ListedTest[] }> = {};

beforeAll(async () => {
	const jobs: (() => Promise<void>)[] = [];
	for (const [name, env] of Object.entries(variants)) {
		byArea[name] = {};
		jobs.push(async () => void (full[name] = await list(env)));
		for (const area of Object.keys(areas)) {
			jobs.push(async () => {
				byArea[name][area] = await list({ ...env, WOBBLE_E2E_AREA: area });
			});
		}
	}
	for (const suite of Object.keys(suites)) {
		jobs.push(async () => {
			const env = { WOBBLE_E2E_SUITE: suite };
			whole[suite] = {
				plain: await list(env),
				narrowed: await list({ ...env, WOBBLE_E2E_AREA: 'persistence' })
			};
		});
	}
	for (const files of parts) {
		for (const suite of Object.keys(files)) {
			jobs.push(async () => {
				const env = { WOBBLE_E2E_SUITE: suite, WOBBLE_E2E_FILES: JSON.stringify(files) };
				const listed = await list(env);
				(inParts[suite] ??= []).push(...listed);
			});
		}
	}
	// Two at a time: the rest of the unit run shares the machine.
	const worker = async () => {
		for (let job = jobs.shift(); job; job = jobs.shift()) await job();
	};
	await Promise.all([worker(), worker()]);
}, 180_000);

afterAll(() => rmSync(outputDir, { recursive: true, force: true }));

describe('e2e selection', () => {
	it('gives every spec file exactly one area', () => {
		expect(specFiles.length).toBeGreaterThan(0);
		expect(specFiles.filter((file) => areasOfSpec(file, areas).length !== 1)).toEqual([]);
	});

	it('has a spec file behind every suite pattern', () => {
		const stale = [...Object.values(suites).flat(), ...uiSpecs].filter(
			(glob) => !specFiles.some((file) => globToRegExp(glob).test(file))
		);
		expect(stale).toEqual([]);
	});

	it.each(Object.keys(variants))('splits %s into areas that add up to the full run', (name) => {
		expect(full[name].length).toBeGreaterThan(0);
		expect(compareAreaListings(full[name], byArea[name], areas)).toEqual([]);
	});

	it.each(Object.keys(suites))('runs %s whole whatever the area', (suite) => {
		expect(whole[suite].plain.length).toBeGreaterThan(0);
		expect(whole[suite].narrowed).toEqual(whole[suite].plain);
	});

	it('leaves no spec file out of the CI jobs, and names none twice', () => {
		const run = parts.flatMap((files) => Object.values(files).flat()).sort();
		// The benchmark is measured by hand or nightly, never on a pull request.
		expect(run).toEqual(specFiles.filter((file) => !globs('benchmark', file)).sort());
	});

	it.each(['regular', 'ui', 'isolated', 'mapping'])(
		'runs each %s test in exactly one CI job',
		(suite) => {
			const keys = (tests: ListedTest[]) =>
				tests.map(({ project, file, title }) => `[${project}] ${file} › ${title}`).sort();
			expect(keys(inParts[suite])).toEqual(keys(full[suite] ?? whole[suite].plain));
		}
	);

	it('lists a changed mapping ui spec in the run its area selects', () => {
		expect(byArea.ui.mapping.map((test) => test.file)).toContain('mapping-grouping.spec.ts');
	});
});
