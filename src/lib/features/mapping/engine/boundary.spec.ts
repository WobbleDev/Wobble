// @module-tag mapping
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

// Mapping's layout code runs without the page around it. ESLint refuses a direct import of
// the page (eslint.config.js); this follows imports all the way down.

const LAYOUT_FOLDERS = ['engine', 'solver', 'renderer'].map(
	(folder) => `src/lib/features/mapping/${folder}`
);

/** Mapping's layout code may only reach relative/generated files, never page or runtime packages. */
const ALLOWED_PACKAGES = new Set<string>();

const PAGE_FILES = [
	/\.svelte(\.(ts|js))?$/,
	/^src\/lib\/(paraglide|i18n)(\/|\.|$)/,
	/^src\/lib\/client\/(?!generated\/)/,
	/^src\/lib\/shell\//,
	/^src\/lib\/features\/mapping\/canvas\//
];

type ReadSource = (file: string) => string | undefined;

/** The file or package an import names. Generated types leave the `.ts` off. */
function resolve(from: string, specifier: string, read: ReadSource): string {
	let target: string;
	if (specifier.startsWith('#lib/')) target = specifier.replace('#lib/', 'src/lib/');
	else if (specifier.startsWith('.')) target = path.posix.join(path.posix.dirname(from), specifier);
	else return specifier;
	return read(target) === undefined && read(`${target}.ts`) !== undefined ? `${target}.ts` : target;
}

/** Each way from `starts` to something refused, as the chain of files that reaches it. */
function boundaryBreaks(starts: string[], read: ReadSource): string[] {
	const breaks: string[] = [];
	const seen = new Set(starts);
	const queue = starts.map((file) => [file]);
	for (const chain of queue) {
		const file = chain[chain.length - 1];
		const source = read(file);
		if (source === undefined) {
			breaks.push(`${chain.join(' -> ')} (no such file)`);
			continue;
		}
		for (const { fileName: specifier } of ts.preProcessFile(source, true, true).importedFiles) {
			const target = resolve(file, specifier, read);
			const next = [...chain, target];
			const isPackage = !target.startsWith('src/');
			if (isPackage ? !ALLOWED_PACKAGES.has(target) : PAGE_FILES.some((p) => p.test(target))) {
				breaks.push(next.join(' -> '));
			} else if (!isPackage && !seen.has(target)) {
				seen.add(target);
				queue.push(next);
			}
		}
	}
	return breaks;
}

function readFromDisk(file: string): string | undefined {
	return existsSync(file) && path.extname(file) ? readFileSync(file, 'utf8') : undefined;
}

describe("Mapping's layout code", () => {
	it('reaches nothing from the page', () => {
		const starts = LAYOUT_FOLDERS.flatMap((folder) =>
			readdirSync(folder, { recursive: true, encoding: 'utf8' })
				.filter(
					(name) =>
						name.endsWith('.ts') &&
						!name.endsWith('.spec.ts') &&
						!name.split(path.sep).includes('wasm')
				)
				.map((name) => `${folder}/${name}`)
		);
		for (const folder of LAYOUT_FOLDERS) {
			expect(starts.some((file) => file.startsWith(`${folder}/`))).toBe(true);
		}

		expect(boundaryBreaks(starts, readFromDisk)).toEqual([]);
	});
});

describe('the walk over imports', () => {
	const start = 'src/lib/features/mapping/solver/start.ts';
	const walk = (files: Record<string, string>) => boundaryBreaks([start], (file) => files[file]);

	it('refuses a direct forbidden import', () => {
		expect(walk({ [start]: "import { m } from '#lib/paraglide/messages.js';" })).toEqual([
			`${start} -> src/lib/paraglide/messages.js`
		]);
	});

	it('names every file on the way to an import reached through two files', () => {
		const files = {
			[start]: "import { a } from './one.ts';",
			'src/lib/features/mapping/solver/one.ts': "export * from '#lib/shared/two.ts';",
			'src/lib/shared/two.ts': "const panel = () => import('./panel.svelte');"
		};

		expect(walk(files)).toEqual([
			`${start} -> src/lib/features/mapping/solver/one.ts -> src/lib/shared/two.ts -> src/lib/shared/panel.svelte`
		]);
	});

	it.each([
		'svelte/reactivity',
		'$app/navigation',
		'@tauri-apps/api/core',
		'#lib/i18n/format.ts',
		'#lib/client/dataset-api.ts',
		'#lib/shell/motion.ts',
		'../canvas/draw.ts',
		'./state.svelte.ts',
		'some-package'
	])('refuses %s', (specifier) => {
		expect(walk({ [start]: `import x from '${specifier}';` })).toHaveLength(1);
	});

	it('allows relative imports, generated types and other files that stay clear', () => {
		const files = {
			[start]: `
				import { helper } from './helper.ts';
				import type { Worker } from '#lib/client/generated/Worker.ts';
			`,
			'src/lib/features/mapping/solver/helper.ts': 'export const helper = 1;',
			'src/lib/client/generated/Worker.ts': "import type { Held } from './Held';",
			'src/lib/client/generated/Held.ts': 'export type Held = string;'
		};

		expect(walk(files)).toEqual([]);
	});
});
