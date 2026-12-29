// Routing rules for `npm run verify`: which checks a set of changed paths needs.
// Plain module (no I/O) so the rules are specced in verify-routing.spec.ts; the
// runner in verify.mjs does the git and process work.

export type AreaMap = Record<string, string[]>;

export interface RoutingConfig {
	/** e2e/areas.json: area name to spec globs. */
	areas: AreaMap;
	/** e2e/suites.json: isolated suite name to spec globs. */
	suites: AreaMap;
	/** e2e/ui-specs.ts: the globs of the specs the `ui` suite runs. */
	uiSpecs: string[];
}

/** The routing config plus the specs there are to select from. */
export interface RouteInput extends RoutingConfig {
	/** The `e2e/` file names. */
	specFiles: string[];
	/** The `e2e/` files that have a `@smoke` test (see `hasSmokeTag`). */
	smokeSpecs: string[];
}

/** `e2e/` spec files by the suite that is to run them. A suite with none is absent. */
export type SuiteFiles = Record<string, string[]>;

export interface Selection {
	/** Run `npm run test:rust`. */
	rust: boolean;
	/** Areas with a whole run (sorted). */
	areas: string[];
	/** Isolated Playwright suites with something to run (sorted). */
	isolatedSuites: string[];
	/** The `ui` suite (in-memory databases) has something to run in full. */
	ui: boolean;
	/** The `@smoke` run has something left to run. */
	smoke: boolean;
	/** The spec files each suite runs in full. */
	files: SuiteFiles;
	/** The spec files each suite runs for their `@smoke` tests only; none is also in `files`. */
	smokeFiles: SuiteFiles;
	/** Why each non-trivial decision was made, for the evidence record. */
	reasons: string[];
}

/** Isolated suites e2e-all.sh runs by default, in its order. */
export const defaultIsolatedSuites = ['isolated', 'mapping'];

const compiled = new Map<string, RegExp>();

/** A glob over an `e2e/` file name as a regex; a leading `**` matches any directory. */
export function globToRegExp(glob: string): RegExp {
	let regex = compiled.get(glob);
	if (!regex) {
		regex = new RegExp(
			`^${glob
				.replace(/[.+^${}()|[\]\\]/g, '\\$&')
				.replaceAll('**/', '(?:.*/)?')
				.replaceAll('*', '[^/]*')}$`
		);
		compiled.set(glob, regex);
	}
	return regex;
}

/** The areas whose globs match an `e2e/` file name. */
export function areasOfSpec(file: string, areas: AreaMap): string[] {
	return Object.entries(areas)
		.filter(([, globs]) => globs.some((glob) => globToRegExp(glob).test(file)))
		.map(([area]) => area);
}

/**
 * The `e2e/` spec files a suite picks out of `files`. `areas` narrows `ui` and `regular`
 * (none means all); the state-owning suites always run whole. `regular` returns every spec
 * of the areas: which of them it then ignores is playwright.config.ts's business, and
 * differs with WebKit.
 */
export function suiteSpecFiles(
	suite: string,
	areas: string[],
	files: string[],
	config: RoutingConfig
): string[] {
	const specs = files.filter((file) => file.endsWith('.spec.ts'));
	const matching = (globs: string[]) =>
		globs.flatMap((glob) => specs.filter((file) => globToRegExp(glob).test(file)));
	if (suite !== 'ui' && suite !== 'regular') return matching(config.suites[suite] ?? []);
	const candidates = suite === 'ui' ? [...new Set(matching(config.uiSpecs))] : specs;
	if (areas.length === 0) return candidates;
	return candidates.filter((file) =>
		areasOfSpec(file, config.areas).some((area) => areas.includes(area))
	);
}

/** Whether a spec's source tags a test `@smoke`. */
export const hasSmokeTag = (source: string) => /\btag:[^\n]*['"]@smoke['"]/.test(source);

/** A test in a Playwright `--list`: project, `e2e/` file and full title identify it. */
export interface ListedTest {
	project: string;
	file: string;
	title: string;
}

/** How a suite's per-area listings differ from its full listing; empty when they add up. */
export function compareAreaListings(
	full: ListedTest[],
	byArea: Record<string, ListedTest[]>,
	areas: AreaMap
): string[] {
	const key = ({ project, file, title }: ListedTest) => `[${project}] ${file} › ${title}`;
	const problems: string[] = [];
	for (const file of new Set(full.map((test) => test.file))) {
		const owners = areasOfSpec(file, areas);
		if (owners.length !== 1) {
			problems.push(`${file}: ${owners.length} areas (${owners.join(', ')}), expected one`);
		}
	}
	for (const area of new Set([...Object.keys(areas), ...Object.keys(byArea)])) {
		const expected = new Set(
			full.filter((test) => areasOfSpec(test.file, areas).includes(area)).map(key)
		);
		const actual = new Set((byArea[area] ?? []).map(key));
		if (expected.size > 0 && actual.size === 0) {
			problems.push(`${area}: no tests listed, ${expected.size} expected`);
			continue;
		}
		for (const test of expected) if (!actual.has(test)) problems.push(`${area}: missing ${test}`);
		for (const test of actual) if (!expected.has(test)) problems.push(`${area}: extra ${test}`);
	}
	return problems;
}

/** What one changed path asks for. The selection is the union over all paths. */
interface Route {
	/** Areas to run whole. */
	areas?: string[];
	/** Single `e2e/` spec files to run on top. */
	specs?: string[];
	/** Run all of `ui`: its inputs changed, or no area owns the path. */
	allUi?: 'input' | 'unowned';
	/** Run the `@smoke` tests of `regular` and `ui`. */
	smoke?: boolean;
}

const featureAreas: Record<string, string[]> = {
	mapping: ['mapping'],
	overview: ['overview'],
	configuration: ['configuration'],
	workers: ['workers'],
	settings: ['settings-ui'],
	// Saved views are used from these two pages and have no specs of their own.
	'saved-views': ['workers', 'mapping']
};

/** The specs a stylesheet change can break on layout, run in full beside the smoke tests. */
const styleSpecs = ['**/no-scroll-*.spec.ts', '**/design-polish.spec.ts'];

/** Paths that change what the `ui` suite runs or its data. */
const isUiInput = (path: string) =>
	/^e2e\/(ui-specs\.ts|fixtures\.ts|font\.ts|scenarios\/.+\.ts)$/.test(path) ||
	/^src\/lib\/(client|contract)\//.test(path) ||
	// The shim holds each `ui` test's database.
	path.startsWith('crates/wobble-dev-shim/');

/** Preview scenario launcher and throwaway shim helpers tested by configuration-preview-scenarios. */
const isPreviewHarnessPath = (path: string) =>
	path === 'scripts/preview-scenario.ts' || path === 'e2e/owned-shim.ts';

/** Shared UI control primitives and shared UI components guarded by shared-controls-contract. */
const isSharedUiPath = (path: string) => /^src\/lib\/(?:components|shared)\/ui\//.test(path);

/** Shared frontend code no single area owns. */
const isSharedPath = (path: string) =>
	/^src\/lib\/(components|shared)\//.test(path) ||
	/^src\/lib\/domain-vocabulary\.ts$/.test(path) ||
	/^src\/app\.(html|css)$/.test(path);

const isRustPath = (path: string) => /\.rs$/.test(path) || /(^|\/)Cargo\.(toml|lock)$/.test(path);

const matchesAny = (file: string, globs: string[]) =>
	globs.some((glob) => globToRegExp(glob).test(file));

function routePath(path: string, config: RouteInput): Route {
	if (path.startsWith('.scratch/') || path.startsWith('docs/') || path.endsWith('.md')) return {};
	if (isPreviewHarnessPath(path)) return { specs: ['configuration-preview-scenarios.spec.ts'] };
	if (/^e2e\/scenarios\/.+\.ts$/.test(path)) {
		return { allUi: 'input', specs: ['configuration-preview-scenarios.spec.ts'] };
	}
	if (isUiInput(path)) return { allUi: 'input' };
	// Unit specs and the verify tooling are proven by `npm test` and `npm run lint`.
	if (/^src\/.*\.spec\.ts$/.test(path) || path.startsWith('src/lib/testing/')) return {};
	if (/^scripts\/verify[\w.-]*$/.test(path)) return {};
	if (path.startsWith('e2e/')) {
		const file = path.slice('e2e/'.length);
		if (!/^[^/]+\.spec\.ts$/.test(file)) return {};
		const owners = areasOfSpec(file, config.areas);
		return owners.length === 1 ? { areas: owners } : {};
	}
	// Anything else outside src/ selects no browser work: the nightly run covers it.
	if (!path.startsWith('src/')) return {};
	const styles = (): Route => ({
		smoke: true,
		specs: config.specFiles.filter((file) => matchesAny(file, styleSpecs))
	});
	if (path.startsWith('src/routes/styles/')) return styles();
	// The app stylesheet that imports them is also a shell file.
	if (path === 'src/routes/layout.css') return { ...styles(), areas: ['shared-shell'] };
	const feature = /^src\/(?:lib\/features|routes)\/([^/]+)\//.exec(path)?.[1];
	if (feature && Object.hasOwn(featureAreas, feature)) {
		const sync = /^src\/lib\/features\/configuration\/(?:.*\/)?configuration-sync-/.test(path);
		return { areas: featureAreas[feature], ...(sync ? { specs: ['worksite-sync.spec.ts'] } : {}) };
	}
	if (path.startsWith('src/lib/shell/') || /^src\/routes\/[^/]+$/.test(path)) {
		return { areas: ['shared-shell'] };
	}
	if (isSharedUiPath(path)) return { smoke: true, specs: ['shared-controls-contract.spec.ts'] };
	if (isSharedPath(path)) return { smoke: true };
	return { allUi: 'unowned' };
}

/** The suite that runs a spec file on Chromium (playwright.config.ts). */
function suiteOfSpec(file: string, config: RoutingConfig): string {
	if (matchesAny(file, config.uiSpecs)) return 'ui';
	const owner = Object.entries(config.suites).find(([, globs]) => matchesAny(file, globs));
	return owner?.[0] ?? 'regular';
}

/** The spec files one path's route asks each suite to run in full. */
function filesOfRoute(route: Route, config: RouteInput): SuiteFiles {
	const files: SuiteFiles = {};
	const add = (suite: string, specs: string[]) => {
		files[suite] = [...(files[suite] ?? []), ...specs];
	};
	for (const area of route.areas ?? []) {
		for (const suite of ['regular', 'ui']) {
			add(suite, suiteSpecFiles(suite, [area], config.specFiles, config));
		}
		// A state-owning suite runs whole when the area owns any of its specs.
		for (const suite of defaultIsolatedSuites) {
			const specs = suiteSpecFiles(suite, [], config.specFiles, config);
			if (specs.some((file) => areasOfSpec(file, config.areas).includes(area))) add(suite, specs);
		}
	}
	for (const file of route.specs ?? []) add(suiteOfSpec(file, config), [file]);
	if (route.allUi) add('ui', suiteSpecFiles('ui', [], config.specFiles, config));
	return files;
}

/** The checks beyond lint, check and test that a set of changed paths needs. */
export function routeChanges(paths: string[], config: RouteInput): Selection {
	const areas = new Set<string>();
	const selected: Record<string, Set<string>> = {};
	const unowned: string[] = [];
	// Many paths ask for the same thing: each distinct route is expanded once.
	const routes = new Map<string, Route>();
	let rust = false;
	let uiInput = false;
	let shared = false;
	for (const path of paths) {
		rust ||= isRustPath(path);
		const route = routePath(path, config);
		for (const area of route.areas ?? []) areas.add(area);
		routes.set(JSON.stringify(route), route);
		if (route.allUi === 'input') uiInput = true;
		if (route.allUi === 'unowned') unowned.push(path);
		shared ||= route.smoke ?? false;
	}

	for (const route of routes.values()) {
		for (const [suite, specs] of Object.entries(filesOfRoute(route, config))) {
			selected[suite] ??= new Set();
			for (const spec of specs) selected[suite].add(spec);
		}
	}

	// `regular` narrowed to specs it ignores finds no tests, and Playwright fails on that.
	const runsInRegular = (file: string) => suiteOfSpec(file, config) === 'regular';
	const files: SuiteFiles = {};
	const smokeFiles: SuiteFiles = {};
	for (const suite of ['regular', ...defaultIsolatedSuites, 'ui']) {
		const specs = [...(selected[suite] ?? [])].sort();
		if (specs.length > 0 && (suite !== 'regular' || specs.some(runsInRegular))) {
			files[suite] = specs;
		}
	}
	if (shared) {
		for (const suite of ['regular', 'ui']) {
			const specs = config.smokeSpecs
				.filter((file) => suiteOfSpec(file, config) === suite && !files[suite]?.includes(file))
				.sort();
			if (specs.length > 0) smokeFiles[suite] = specs;
		}
	}

	const reasons: string[] = [];
	if (rust) reasons.push('Rust or Cargo files changed');
	if (uiInput) reasons.push('ui suite inputs changed');
	if (unowned.length > 0) {
		const more = unowned.length > 1 ? ` (and ${unowned.length - 1} more)` : '';
		reasons.push(`all of ui: no area owns ${unowned[0]}${more}`);
	}
	const uiOwners = [...areas]
		.sort()
		.filter((area) => suiteSpecFiles('ui', [area], config.specFiles, config).length > 0);
	if (uiOwners.length > 0) reasons.push(`area owns ui specs: ${uiOwners.join(', ')}`);
	const smoke = Object.keys(smokeFiles).length > 0;
	if (smoke) reasons.push('shared frontend code changed: @smoke subset');

	return {
		rust,
		areas: [...areas].sort(),
		isolatedSuites: defaultIsolatedSuites.filter((suite) => suite in files),
		ui: 'ui' in files,
		smoke,
		files,
		smokeFiles,
		reasons
	};
}

/**
 * The parallel CI jobs a pull request's browser run is split into: (1) the first half of
 * `regular`, (2) the rest of `regular` plus the state-owning suites, (3) `ui`.
 */
export const browserParts = [1, 2, 3] as const;
export type BrowserPart = (typeof browserParts)[number];

/**
 * The full merge set (every `regular`, `mapping` and `ui` spec), with the `isolated` specs
 * only where the change selects them; the nightly run covers the rest.
 */
export function fullSelection(selection: Selection, config: RouteInput): Selection {
	const all = (suite: string) =>
		suiteSpecFiles(suite, [], config.specFiles, config)
			.filter((file) => suiteOfSpec(file, config) === suite)
			.sort();
	const isolated = selection.files.isolated;
	const files: SuiteFiles = {
		regular: all('regular'),
		...(isolated ? { isolated } : {}),
		mapping: all('mapping'),
		ui: all('ui')
	};
	return {
		...selection,
		areas: [],
		isolatedSuites: defaultIsolatedSuites.filter((suite) => suite in files),
		ui: true,
		smoke: false,
		files,
		smokeFiles: {},
		reasons: [...selection.reasons, 'full browser set']
	};
}

/** Cut sorted spec files into two runs of neighbours with about the same number of tests. */
function halves(specs: string[], testCount: (file: string) => number): [string[], string[]] {
	const total = specs.reduce((sum, file) => sum + testCount(file), 0);
	let before = 0;
	let cut = 0;
	while (cut < specs.length && before + testCount(specs[cut]) / 2 < total / 2) {
		before += testCount(specs[cut]);
		cut++;
	}
	return [specs.slice(0, cut), specs.slice(cut)];
}

/** The share of `files` that one CI job runs. The parts together run each spec once. */
function filesOfPart(
	files: SuiteFiles,
	part: BrowserPart,
	config: RouteInput,
	testCount: (file: string) => number
): SuiteFiles {
	const picked: SuiteFiles = {};
	for (const [suite, specs] of Object.entries(files)) {
		let mine: string[];
		if (suite === 'ui') {
			mine = part === 3 ? specs : [];
		} else if (suite === 'regular') {
			// An area's `regular` selection also names specs that other suites own.
			const own = specs.filter((file) => suiteOfSpec(file, config) === 'regular').sort();
			mine = part === 3 ? [] : halves(own, testCount)[part - 1];
		} else {
			mine = part === 2 ? specs : [];
		}
		if (mine.length > 0) picked[suite] = mine;
	}
	return picked;
}

/** A selection narrowed to one CI job's share of the browser runs. */
export function selectionPart(
	selection: Selection,
	part: BrowserPart,
	config: RouteInput,
	testCount: (file: string) => number
): Selection {
	const files = filesOfPart(selection.files, part, config, testCount);
	const smokeFiles = filesOfPart(selection.smokeFiles, part, config, testCount);
	return {
		...selection,
		isolatedSuites: defaultIsolatedSuites.filter((suite) => suite in files),
		ui: 'ui' in files,
		smoke: Object.keys(smokeFiles).length > 0,
		files,
		smokeFiles
	};
}

export interface CheckPlan {
	name: string;
	command: string;
	args: string[];
	env: Record<string, string>;
}

/** What CI's required `rust` and `browser` jobs run again on a pull request, by the same rules. */
export const ciRunsIt = ({ name }: CheckPlan) => name === 'test:rust' || name.startsWith('e2e:');

/** Lint, check and test always; then Rust and Playwright as selected. Sequential. */
export function planChecks(selection: Selection, port: string): CheckPlan[] {
	const plan: CheckPlan[] = ['lint', 'check', 'test'].map((script) => ({
		name: script,
		command: 'npm',
		args: ['run', script],
		env: {}
	}));
	if (selection.rust) {
		plan.push({ name: 'test:rust', command: 'npm', args: ['run', 'test:rust'], env: {} });
	}
	const browser = (name: string, files: SuiteFiles, env: Record<string, string> = {}) => {
		if (Object.keys(files).length === 0) return;
		plan.push({
			name,
			command: 'scripts/e2e-all.sh',
			args: Object.keys(files),
			env: { WOBBLE_E2E_PORT: port, WOBBLE_E2E_FILES: JSON.stringify(files), ...env }
		});
	};
	// The smoke run is its own invocation: a suite can also run other files in full.
	browser('e2e:smoke', selection.smokeFiles, { WOBBLE_E2E_GREP: '@smoke' });
	const onlyUi = Object.keys(selection.files).join() === 'ui';
	const label = selection.areas.join('+') || (onlyUi ? 'ui' : 'specs');
	browser(`e2e:${label}`, selection.files);
	return plan;
}
