import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { uiSpecs } from '../e2e/ui-specs.ts';
import {
	areasOfSpec,
	browserParts,
	ciRunsIt,
	selectionPart,
	type BrowserPart,
	compareAreaListings,
	globToRegExp,
	hasSmokeTag,
	planChecks,
	routeChanges,
	suiteSpecFiles,
	type ListedTest,
	type RouteInput,
	type RoutingConfig,
	type Selection
} from './verify-routing.ts';

const specFiles = readdirSync('e2e').filter((file) => file.endsWith('.spec.ts'));
const config: RouteInput = {
	specFiles,
	smokeSpecs: specFiles.filter((file) => hasSmokeTag(readFileSync(`e2e/${file}`, 'utf8'))),
	areas: JSON.parse(readFileSync('e2e/areas.json', 'utf8')),
	suites: JSON.parse(readFileSync('e2e/suites.json', 'utf8')),
	uiSpecs: ['**/overview-default.spec.ts', '**/mapping-table.spec.ts']
};
const route = (...paths: string[]) => routeChanges(paths, config);

describe('e2e area assignment', () => {
	it('puts every spec in exactly one area', () => {
		const specs = readdirSync('e2e').filter((file) => file.endsWith('.spec.ts'));
		const unassigned = specs.filter((file) => areasOfSpec(file, config.areas).length !== 1);
		expect(specs.length).toBeGreaterThan(0);
		expect(unassigned).toEqual([]);
	});

	it('keeps every isolated suite spec inside a single area', () => {
		for (const globs of Object.values(config.suites)) {
			for (const glob of globs) {
				expect(areasOfSpec(glob.replace('**/', ''), config.areas)).toHaveLength(1);
			}
		}
	});
});

describe('suiteSpecFiles', () => {
	const small: RoutingConfig = {
		areas: { mapping: ['**/mapping-*.spec.ts'], workers: ['**/workers-*.spec.ts'] },
		suites: { isolated: ['**/workers-fresh.spec.ts'] },
		uiSpecs: ['**/mapping-grouping.spec.ts']
	};
	const files = [
		'fixtures.ts',
		'mapping-grouping.spec.ts',
		'mapping-scene.spec.ts',
		'workers-fresh.spec.ts'
	];
	const select = (suite: string, ...areas: string[]) => suiteSpecFiles(suite, areas, files, small);

	it('narrows ui by what an area glob matches, not by how it is written', () => {
		expect(select('ui', 'mapping')).toEqual(['mapping-grouping.spec.ts']);
		expect(select('ui', 'workers')).toEqual([]);
		expect(select('ui')).toEqual(['mapping-grouping.spec.ts']);
	});

	it('narrows regular by area and leaves the ignoring to the config', () => {
		expect(select('regular', 'mapping')).toEqual([
			'mapping-grouping.spec.ts',
			'mapping-scene.spec.ts'
		]);
		expect(select('regular')).toEqual(files.slice(1));
	});

	it('runs a state-owning suite whole whatever the areas', () => {
		expect(select('isolated', 'mapping')).toEqual(['workers-fresh.spec.ts']);
	});
});

describe('compareAreaListings', () => {
	const areas = { mapping: ['mapping-*.spec.ts'], workers: ['workers-*.spec.ts'], empty: [] };
	const listed = (file: string, title = 'works'): ListedTest => ({ project: 'ui', file, title });
	const mapping = listed('mapping-a.spec.ts');
	const workers = listed('workers-a.spec.ts');
	const full = [mapping, workers];

	it('accepts lists that add up, skipping an area with no tests', () => {
		expect(compareAreaListings(full, { mapping: [mapping], workers: [workers] }, areas)).toEqual(
			[]
		);
	});

	it('fails on a missing test', () => {
		const second = listed('mapping-a.spec.ts', 'also works');
		const byArea = { mapping: [mapping], workers: [workers] };
		expect(compareAreaListings([...full, second], byArea, areas)).toEqual([
			'mapping: missing [ui] mapping-a.spec.ts › also works'
		]);
	});

	it('fails on an extra test, including one that belongs to another area', () => {
		const byArea = { mapping: [mapping, workers], workers: [workers] };
		expect(compareAreaListings(full, byArea, areas)).toEqual([
			'mapping: extra [ui] workers-a.spec.ts › works'
		]);
	});

	it('fails on a file with two owners', () => {
		const shared = { ...areas, workers: ['workers-*.spec.ts', 'mapping-*.spec.ts'] };
		const byArea = { mapping: [mapping], workers: [mapping, workers] };
		expect(compareAreaListings(full, byArea, shared)).toEqual([
			'mapping-a.spec.ts: 2 areas (mapping, workers), expected one'
		]);
	});

	it('fails on zero tests where some were expected', () => {
		expect(compareAreaListings(full, { mapping: [], workers: [workers] }, areas)).toEqual([
			'mapping: no tests listed, 1 expected'
		]);
	});
});

describe('routeChanges', () => {
	it('adds nothing for documentation, scratch files and unit specs', () => {
		const selection = route('AGENTS.md', '.scratch/x/y.md', 'src/lib/shared/text/text.spec.ts');
		expect(selection).toMatchObject({ rust: false, areas: [], isolatedSuites: [], ui: false });
	});

	it('adds Rust checks for Rust and Cargo files and selects no browser work', () => {
		expect(route('crates/wobble-core/src/lib.rs')).toMatchObject({
			rust: true,
			areas: [],
			isolatedSuites: []
		});
		expect(route('Cargo.lock')).toMatchObject({ rust: true, areas: [] });
	});

	it('selects only the feature area for a feature change', () => {
		const selection = route('src/lib/features/overview/bullseye.ts');
		expect(selection.areas).toEqual(['overview']);
	});

	it('selects nothing for a markdown change', () => {
		expect(route('docs/agents/testing.md', 'README.md')).toMatchObject({
			areas: [],
			isolatedSuites: []
		});
	});

	it('maps a settings change to the isolated suite', () => {
		const selection = route('src/routes/settings/+page.svelte');
		expect(selection.areas).toEqual(['settings-ui']);
		expect(selection.isolatedSuites).toEqual(['isolated']);
	});

	it('maps a spec to its own area', () => {
		expect(route('e2e/overview-bullseye.spec.ts').areas).toEqual(['overview']);
		expect(route('e2e/create-first-worksite.spec.ts')).toMatchObject({
			areas: ['persistence'],
			isolatedSuites: ['isolated']
		});
	});

	it('maps the shell to the shared-shell area', () => {
		expect(route('src/lib/shell/navigation-rail.svelte').areas).toEqual(['shared-shell']);
	});

	it.each([
		['messages/en.json'],
		['static/icon.svg'],
		['playwright.config.ts'],
		['package.json'],
		['e2e/areas.json'],
		['somewhere/unknown.txt']
	])('selects no browser work for %s', (path) => {
		expect(route(path)).toMatchObject({ areas: [], isolatedSuites: [] });
	});

	it.each([
		['src/lib/client/call.ts'],
		['src/lib/contract/scenario-decode.spec.ts'],
		['e2e/fixtures.ts'],
		['e2e/ui-specs.ts'],
		['e2e/scenarios/workers-filtered.ts'],
		['crates/wobble-dev-shim/src/main.rs'],
		['e2e/overview-default.spec.ts']
	])('selects the ui suite for %s', (path) => {
		expect(route(path).ui).toBe(true);
	});

	it('pairs a run with the ui suite only when the area owns a ui spec', () => {
		const selection = route('src/lib/features/mapping/x.ts');
		expect(selection.ui).toBe(true);
		expect(selection.reasons).toContain('area owns ui specs: mapping');
		expect(route('src/lib/features/workers/x.ts')).toMatchObject({ areas: ['workers'], ui: false });
		expect(route('src/lib/shared/text/text.ts').ui).toBe(false);
	});

	it('does not repeat the ui reason when its inputs changed', () => {
		const selection = route('e2e/fixtures.ts');
		expect(selection.ui).toBe(true);
		expect(selection.reasons).toEqual(['ui suite inputs changed']);
	});

	it.each([
		['src/lib/domain-vocabulary.ts'],
		['src/lib/components/ui/button/button.svelte'],
		['src/lib/shared/text/text.ts'],
		['src/app.html'],
		['src/app.css']
	])('selects the smoke subset for shared code %s', (path) => {
		const selection = route(path);
		expect(selection).toMatchObject({ smoke: true, areas: [], isolatedSuites: [] });
		expect(selection.reasons).toContain('shared frontend code changed: @smoke subset');
	});

	it('keeps smoke when an area runs, and leaves it out for a unit spec or other paths', () => {
		expect(route('src/lib/shared/text/text.ts', 'src/lib/features/overview/x.ts').smoke).toBe(true);
		expect(route('src/lib/shared/text/text.spec.ts').smoke).toBe(false);
		expect(route('src/lib/i18n/index.ts').smoke).toBe(false);
	});

	it('runs the serial mapping suite for a mapping change', () => {
		expect(route('src/lib/features/mapping/x.ts').isolatedSuites).toEqual(['mapping']);
		expect(route('e2e/mapping-touch.spec.ts').isolatedSuites).toEqual(['mapping']);
	});

	it('combines areas and keeps Rust separate from the full set', () => {
		const selection = route(
			'src/lib/features/workers/x.ts',
			'src/lib/features/overview/y.ts',
			'a.rs'
		);
		expect(selection.rust).toBe(true);
		expect(selection.areas).toEqual(['overview', 'workers']);
	});
});

describe('planChecks', () => {
	const names = (selection: ReturnType<typeof route>) =>
		planChecks(selection, '1234').map((check) => check.name);

	it('always runs lint, check and test in order', () => {
		expect(names(route('AGENTS.md'))).toEqual(['lint', 'check', 'test']);
	});

	it('runs only the ui suite when only its inputs changed', () => {
		const plan = planChecks(route('src/lib/client/call.ts'), '1234');
		expect(plan[plan.length - 1]).toMatchObject({ name: 'e2e:ui', args: ['ui'] });
	});

	it('adds Rust, then the narrowed browser run with its area filter', () => {
		const plan = planChecks(route('a.rs', 'src/lib/features/mapping/x.ts'), '1234');
		expect(plan.map((check) => check.name)).toEqual([
			'lint',
			'check',
			'test',
			'test:rust',
			'e2e:mapping'
		]);
		const e2e = plan[plan.length - 1];
		expect(e2e.args).toEqual(['regular', 'mapping', 'ui']);
		expect(e2e.env).toEqual({
			WOBBLE_E2E_PORT: '1234',
			WOBBLE_E2E_FILES: JSON.stringify(route('src/lib/features/mapping/x.ts').files)
		});
	});

	it('leaves to CI only the Rust and browser checks', () => {
		const plan = planChecks(route('a.rs', 'src/lib/features/mapping/x.ts'), '1234');
		expect(plan.filter(ciRunsIt).map((check) => check.name)).toEqual(['test:rust', 'e2e:mapping']);
	});

	// `verify --leave-to-ci` leaves `test:rust` to this job, so its paths must take in every file
	// that makes the local run add it. A lockfile change runs everything in CI.
	it('has a CI Rust job for every tracked file that asks for test:rust here', () => {
		const workflow = readFileSync('.github/workflows/ci.yml', 'utf8');
		const pattern = /if grep -qE '([^']+)' <<<"\$files"; then\n\s+rust=true/.exec(workflow)?.[1];
		expect(pattern).toBeDefined();
		const files = execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' }).split('\0');
		const local = files.filter((file) => file && route(file).rust);
		expect(local.length).toBeGreaterThan(0);
		expect(
			local.filter((file) => !new RegExp(pattern!).test(file) && !file.endsWith('Cargo.lock'))
		).toEqual([]);
	});

	// CI runs no browser or Rust job for a change that is all documentation.
	it('asks for no Rust or browser check here where CI counts a file as documentation', () => {
		const workflow = readFileSync('.github/workflows/ci.yml', 'utf8');
		const pattern = /if grep -vE '([^']+)' <<<"\$files" \| grep -q \.; then\n\s+code=true/.exec(
			workflow
		)?.[1];
		expect(pattern).toBeDefined();
		const files = execFileSync('git', ['ls-files', '-z'], { encoding: 'utf8' }).split('\0');
		const docs = files.filter((file) => file && new RegExp(pattern!).test(file));
		expect(docs.length).toBeGreaterThan(0);
		expect(docs.filter((file) => planChecks(route(file), '1').some(ciRunsIt))).toEqual([]);
	});

	it('runs the @smoke subset of the regular suite for shared code', () => {
		const plan = planChecks(route('src/lib/shared/text/text.ts'), '1234');
		expect(plan[plan.length - 1]).toMatchObject({
			name: 'e2e:smoke',
			command: 'scripts/e2e-all.sh',
			args: ['regular'],
			env: { WOBBLE_E2E_PORT: '1234', WOBBLE_E2E_GREP: '@smoke' }
		});
	});
});

// One describe per row of the table in issue #391, with the real `ui` spec list.
describe('routeChanges, row by row', () => {
	const real: RouteInput = { ...config, uiSpecs };
	const select = (...paths: string[]) => routeChanges(paths, real);
	const all = (suite: string) => suiteSpecFiles(suite, [], specFiles, real).sort();
	const inArea = (suite: string, ...areas: string[]) =>
		suiteSpecFiles(suite, areas, specFiles, real).sort();
	const smoke = {
		regular: ['operation-feedback.spec.ts', 'startup-loading.spec.ts'],
		ui: ['keyboard-shortcuts.spec.ts']
	};

	it('runs a feature or route folder as its area', () => {
		for (const path of ['src/lib/features/overview/x.ts', 'src/routes/overview/+page.svelte']) {
			expect(select(path)).toMatchObject({
				areas: ['overview'],
				files: { regular: inArea('regular', 'overview'), ui: inArea('ui', 'overview') },
				smokeFiles: {}
			});
		}
		expect(select('src/lib/features/settings/x.ts').files.isolated).toEqual(all('isolated'));
		expect(select('src/lib/features/mapping/x.ts').files.mapping).toEqual(all('mapping'));
	});

	it.each([
		['src/lib/client/call.ts'],
		['src/lib/contract/scenario.json'],
		['e2e/fixtures.ts'],
		['e2e/ui-specs.ts']
	])('runs all of ui for %s', (path) => {
		const selection = select(path);
		expect(selection.files).toEqual({ ui: all('ui') });
		expect(selection.reasons).toEqual(['ui suite inputs changed']);
	});

	it('runs every ui spec for a client change with a Settings change', () => {
		const selection = select('src/lib/client/call.ts', 'src/routes/settings/+page.svelte');
		expect(selection.files.ui).toEqual(all('ui'));
		expect(selection.files.isolated).toEqual(all('isolated'));
		expect(selection.files.regular).toEqual(inArea('regular', 'settings-ui'));
	});

	it.each([
		['src/lib/shared/text/text.ts'],
		['src/lib/domain-vocabulary.ts'],
		['src/app.html'],
		['src/app.css']
	])('runs only @smoke in regular and ui for %s', (path) => {
		expect(select(path)).toMatchObject({ files: {}, smokeFiles: smoke });
	});

	it.each([
		['src/lib/components/ui/button/button.svelte'],
		['src/lib/components/ui/dialog/dialog-content.svelte'],
		['src/lib/shared/ui/section-card.svelte']
	])('runs shared-controls-contract alongside @smoke for shared UI %s', (path) => {
		expect(select(path)).toMatchObject({
			files: { ui: ['shared-controls-contract.spec.ts'] },
			smokeFiles: smoke
		});
	});

	it('routes preview-scenario launcher and owned-shim changes to configuration-preview-scenarios', () => {
		for (const path of ['scripts/preview-scenario.ts', 'e2e/owned-shim.ts']) {
			expect(select(path)).toMatchObject({
				files: { regular: ['configuration-preview-scenarios.spec.ts'] },
				smokeFiles: {}
			});
		}
	});

	it('routes scenario changes to both all ui specs and configuration-preview-scenarios', () => {
		const selection = select('e2e/scenarios/sync-review.ts');
		expect(selection.files).toEqual({
			regular: ['configuration-preview-scenarios.spec.ts'],
			ui: all('ui')
		});
		expect(selection.smokeFiles).toEqual({});
	});

	it('merges mixed shared-UI, shell, and preview diffs without duplicating full and smoke specs', () => {
		const selection = select(
			'src/lib/components/ui/button/button.svelte',
			'src/lib/shell/app-shell.svelte',
			'scripts/preview-scenario.ts'
		);
		expect(selection.files.ui).toContain('shared-controls-contract.spec.ts');
		expect(selection.files.ui).toContain('keyboard-shortcuts.spec.ts');
		expect(selection.files.regular).toContain('configuration-preview-scenarios.spec.ts');
		expect(selection.files.regular).toContain('startup-loading.spec.ts');
		// Specs already selected in full must never repeat in smokeFiles.
		for (const suite of ['regular', 'ui'] as const) {
			const full = new Set(selection.files[suite] ?? []);
			const dupes = (selection.smokeFiles[suite] ?? []).filter((file) => full.has(file));
			expect(dupes).toEqual([]);
		}
	});

	it('adds the layout specs for a stylesheet', () => {
		expect(select('src/routes/styles/no-scroll.css')).toMatchObject({
			files: {
				isolated: ['no-scroll-density.spec.ts'],
				ui: ['design-polish.spec.ts', 'no-scroll-surfaces.spec.ts']
			},
			smokeFiles: smoke
		});
	});

	it('adds them to the shell for the stylesheet that imports the others', () => {
		expect(select('src/routes/layout.css')).toEqual(
			select('src/routes/styles/glass.css', 'src/routes/+layout.svelte')
		);
		expect(select('src/routes/layout.css').areas).toEqual(['shared-shell']);
	});

	it('runs workers and mapping for saved views', () => {
		const selection = select('src/lib/features/saved-views/x.ts');
		expect(selection).toEqual(
			select('src/lib/features/workers/x.ts', 'src/lib/features/mapping/x.ts')
		);
		expect(selection.areas).toEqual(['mapping', 'workers']);
	});

	it('runs the Spanish Mapping spec for a Mapping change', () => {
		expect(select('src/lib/features/mapping/x.ts').files.ui).toContain(
			'i18n-overview-mapping.spec.ts'
		);
	});

	it('adds the Worksite sync spec for configuration sync', () => {
		const selection = select('src/lib/features/configuration/configuration-sync-well.svelte');
		expect(selection.areas).toEqual(['configuration']);
		expect(selection.files.regular).toEqual(
			[...inArea('regular', 'configuration'), 'worksite-sync.spec.ts'].sort()
		);
		expect(
			select('src/lib/features/configuration/configuration-editor.svelte').files.regular
		).not.toContain('worksite-sync.spec.ts');
	});

	it('runs a browser spec as its own area, skipping a suite with nothing to run', () => {
		expect(select('e2e/overview-bullseye.spec.ts')).toEqual(
			select('src/lib/features/overview/x.ts')
		);
		// persistence has no ui spec.
		expect(Object.keys(select('e2e/operation-feedback.spec.ts').files)).toEqual([
			'regular',
			'isolated'
		]);
	});

	it.each([
		['src/lib/i18n/locale.ts'],
		['src/lib/hooks/is-mobile.svelte.ts'],
		['src/lib/utils.ts'],
		['src/hooks.server.ts'],
		['src/lib/features/not-yet-known/x.ts'],
		['src/routes/not-yet-known/+page.svelte']
	])('runs all of ui and says why for %s', (path) => {
		const selection = select(path);
		expect(selection.files).toEqual({ ui: all('ui') });
		expect(selection.reasons).toEqual([`all of ui: no area owns ${path}`]);
	});

	it('counts the other unowned paths in one reason', () => {
		expect(select('src/lib/utils.ts', 'src/hooks.server.ts').reasons).toEqual([
			'all of ui: no area owns src/lib/utils.ts (and 1 more)'
		]);
	});

	it.each([
		['README.md'],
		['docs/MAINTAINING.md'],
		['src/lib/client/README.md'],
		['src/lib/features/workers/x.spec.ts'],
		['src/lib/shared/text/text.spec.ts'],
		['src/lib/testing/x.ts'],
		['scripts/verify-routing.ts'],
		['scripts/verify.mjs'],
		['crates/wobble-core/src/lib.rs'],
		['src-tauri/src/main.rs'],
		['messages/en.json'],
		['e2e/map.ts'],
		['somewhere/unknown.txt']
	])('runs no browser test for %s', (path) => {
		expect(select(path)).toMatchObject({ files: {}, smokeFiles: {} });
	});

	it('leaves out of smoke the files already run in full', () => {
		const selection = select('src/lib/shared/text/text.ts', 'src/lib/client/call.ts');
		expect(selection.smokeFiles).toEqual({ regular: smoke.regular });
		const covered = select(
			'src/lib/shared/text/text.ts',
			'src/lib/client/call.ts',
			'e2e/startup-loading.spec.ts',
			'e2e/operation-feedback.spec.ts'
		);
		expect(covered).toMatchObject({ smoke: false, smokeFiles: {} });
		expect(planChecks(covered, '1234').map((check) => check.name)).not.toContain('e2e:smoke');
	});

	it('plans the smoke run apart from the full runs', () => {
		const selection = select('src/routes/styles/glass.css');
		expect(planChecks(selection, '1234').slice(3)).toEqual([
			{
				name: 'e2e:smoke',
				command: 'scripts/e2e-all.sh',
				args: ['regular', 'ui'],
				env: {
					WOBBLE_E2E_PORT: '1234',
					WOBBLE_E2E_GREP: '@smoke',
					WOBBLE_E2E_FILES: JSON.stringify(selection.smokeFiles)
				}
			},
			{
				name: 'e2e:specs',
				command: 'scripts/e2e-all.sh',
				args: ['isolated', 'ui'],
				env: {
					WOBBLE_E2E_PORT: '1234',
					WOBBLE_E2E_FILES: JSON.stringify(selection.files)
				}
			}
		]);
	});

	it('never loses a test when a second path is added', () => {
		const rows = [
			'src/lib/features/overview/x.ts',
			'src/routes/settings/+page.svelte',
			'src/lib/client/call.ts',
			'e2e/fixtures.ts',
			'src/lib/shared/text/text.ts',
			'src/lib/components/ui/button/button.svelte',
			'src/lib/shared/ui/section-card.svelte',
			'scripts/preview-scenario.ts',
			'e2e/scenarios/sync-review.ts',
			'src/routes/styles/glass.css',
			'src/lib/features/saved-views/x.ts',
			'src/lib/features/configuration/configuration-sync-well.svelte',
			'e2e/startup-loading.spec.ts',
			'e2e/i18n-overview-mapping.spec.ts',
			'src/lib/utils.ts',
			'README.md'
		];
		const entries = (files: Selection['files']) =>
			Object.entries(files).flatMap(([suite, specs]) => specs.map((spec) => `${suite}:${spec}`));
		const single = new Map(rows.map((path) => [path, select(path)]));
		for (const first of rows) {
			for (const second of rows) {
				const both = select(first, second);
				const full = new Set(entries(both.files));
				const tagged = new Set([...full, ...entries(both.smokeFiles)]);
				for (const alone of [single.get(first)!, single.get(second)!]) {
					const label = `${first} + ${second}`;
					expect([label, entries(alone.files).filter((e) => !full.has(e))]).toEqual([label, []]);
					expect([label, entries(alone.smokeFiles).filter((e) => !tagged.has(e))]).toEqual([
						label,
						[]
					]);
				}
			}
		}
	});
});

describe('selectionPart', () => {
	const count = () => 1;
	const share = (paths: string[], part: BrowserPart) =>
		selectionPart(route(...paths), part, config, count);

	it('shares a scoped run between the jobs, each selected spec once', () => {
		// One area plus the smoke run that shared code adds.
		const paths = [
			'src/lib/features/settings/settings-page.svelte',
			'src/lib/components/button.svelte'
		];
		const whole = route(...paths);
		for (const kind of ['files', 'smokeFiles'] as const) {
			const run = browserParts.flatMap((part) => Object.values(share(paths, part)[kind]).flat());
			// An area's `regular` list also names specs another suite owns and runs.
			const owned = [...config.uiSpecs, ...Object.values(config.suites).flat()];
			const expected = Object.entries(whole[kind]).flatMap(([suite, files]) =>
				suite === 'regular'
					? files.filter((file) => !owned.some((glob) => globToRegExp(glob).test(file)))
					: files
			);
			expect(run.sort()).toEqual(expected.sort());
			expect(new Set(run).size).toBe(run.length);
		}
	});

	it('leaves a job with nothing to run without a browser check', () => {
		const paths = ['docs/MAINTAINING.md'];
		for (const part of browserParts) {
			expect(planChecks(share(paths, part), '0').map((check) => check.name)).toEqual([
				'lint',
				'check',
				'test'
			]);
		}
	});
});
