import prettier from 'eslint-config-prettier';
import path from 'node:path';
import js from '@eslint/js';
import svelte from 'eslint-plugin-svelte';
import { defineConfig, includeIgnoreFile } from 'eslint/config';
import globals from 'globals';
import ts from 'typescript-eslint';

const gitignorePath = path.resolve(import.meta.dirname, '.gitignore');

// A later config object replaces a rule's options rather than adding to them, so every
// `no-restricted-imports` block below repeats this pattern.
const relativeImportsNameTheirExtension = {
	// SvelteKit's generated ./$types is virtual and has no extension.
	regex: '^\\.{1,2}/(?!\\$types$)(?!.*\\.(ts|js|svelte|json|css)$).*$',
	message: 'Relative imports name their file extension (.ts, .svelte.ts, .svelte).'
};
// Reloading every page load skips the Active Worksite's owner, so what it shows may be out of date.
const reloadThroughTheOwner =
	'Reload through the Active Worksite (getActiveWorksite().refresh or .open), which reads the data again first.';

const featuresStayClearOfShell = {
	regex: '^(#lib|(\\.\\./)+)/?shell/(?!.*motion)',
	message: 'src/lib/features/ must not import from shell/ (other than motion tokens).'
};

export default defineConfig(
	includeIgnoreFile(gitignorePath),
	{
		// Nested worktrees, build output and generated artefacts are not project source.
		ignores: [
			'.worktrees/**',
			'.svelte-kit/**',
			'build/**',
			'test-results/**',
			'.playwright-mcp/**',
			'.dsh/**',
			'agent/**',
			'.archify/**',
			'target/**',
			'src-tauri/gen/**',
			'src-tauri/icons/**',
			'src/lib/paraglide/**',
			'src/lib/features/mapping/solver/wasm/**'
		]
	},
	js.configs.recommended,
	ts.configs.recommended,
	svelte.configs.recommended,
	prettier,
	svelte.configs.prettier,
	{
		languageOptions: { globals: { ...globals.browser, ...globals.node } },
		rules: {
			// typescript-eslint strongly recommend that you do not use the no-undef lint rule on TypeScript projects.
			// see: https://typescript-eslint.io/troubleshooting/faqs/eslint/#i-get-errors-from-the-no-undef-rule-about-global-variables-not-being-defined-even-though-there-are-no-typescript-errors
			'no-undef': 'off'
		}
	},
	{
		files: ['**/*.svelte', '**/*.svelte.ts', '**/*.svelte.js'],
		languageOptions: {
			parserOptions: {
				projectService: true,
				extraFileExtensions: ['.svelte'],
				parser: ts.parser
			}
		}
	},
	{
		// Generated Rust-to-TypeScript client bindings are overwritten by ts-rs export.
		ignores: ['src/lib/client/generated/**']
	},
	{
		// Override or add rule settings here, such as:
		// 'svelte/button-has-type': 'error'
		rules: {}
	},
	{
		files: ['src/**/*.{ts,js,svelte}', 'e2e/**/*.{ts,js}'],
		rules: {
			'no-restricted-imports': ['error', { patterns: [relativeImportsNameTheirExtension] }]
		}
	},
	{
		// Playwright's own `test` draws with whatever fonts the machine has.
		files: ['e2e/**/*.{ts,js}'],
		ignores: ['e2e/font.ts'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					paths: [
						{
							name: '@playwright/test',
							importNames: ['test'],
							message: "Take `test` from './fixtures.ts' or './font.ts', which pin the font."
						}
					],
					patterns: [relativeImportsNameTheirExtension]
				}
			]
		}
	},
	{
		files: ['src/**/*.{ts,js,svelte}'],
		rules: {
			'no-restricted-syntax': [
				'error',
				{
					selector:
						"ImportDeclaration[source.value='$app/navigation'] > ImportSpecifier[imported.name=/^(invalidateAll|refreshAll)$/]",
					message: reloadThroughTheOwner
				},
				{
					selector:
						"ImportDeclaration[source.value='$app/navigation'] > ImportNamespaceSpecifier, ExportNamedDeclaration[source.value='$app/navigation'] > ExportSpecifier[local.name=/^(invalidateAll|refreshAll)$/], ExportAllDeclaration[source.value='$app/navigation']",
					message: reloadThroughTheOwner
				},
				// An alias would hide a call from the `goto` selector below.
				{
					selector:
						"ImportDeclaration[source.value='$app/navigation'] > ImportSpecifier[imported.name='goto'][local.name!='goto'], ImportExpression[source.value='$app/navigation']",
					message: reloadThroughTheOwner
				},
				// Any value but a literal `false`, under a plain or a quoted key.
				{
					selector:
						"CallExpression[callee.name='goto'] Property:matches([key.name=/^(invalidateAll|refreshAll)$/], [key.value=/^(invalidateAll|refreshAll)$/]):not([value.value=false])",
					message: reloadThroughTheOwner
				}
			]
		}
	},
	{
		files: [
			// The owner's own instance: it reruns the page loads after it has read the data.
			'src/lib/shell/active-worksite.ts',
			// Starts the first load after unlocking, when the owner holds no data yet.
			'src/lib/shell/boot/boot-screen.svelte'
		],
		rules: { 'no-restricted-syntax': 'off' }
	},
	{
		// Browser tests name actions. \u002F is `/`, which a selector's pattern cannot hold.
		files: ['e2e/**/*.{ts,js}'],
		ignores: ['e2e/calls.ts'],
		rules: {
			'no-restricted-syntax': [
				'error',
				...[
					'Literal[value=/\\u002F(call$|call[?#]|shim\\u002F)/]',
					'TemplateElement[value.raw=/\\u002F(call$|call[?#]|shim\\u002F)/]',
					'Literal[regex.pattern=/\\u002F(call|shim)\\b/]'
				].map((selector) => ({
					selector,
					message: 'Name the action from e2e/calls.ts, not its address.'
				}))
			]
		}
	},
	{
		files: ['src/lib/components/ui/**/*.{ts,svelte}'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					patterns: [
						relativeImportsNameTheirExtension,
						{
							regex: '^(#lib/|(?:\\.\\./)+)shell/',
							message: 'Pass shell behavior into controls through props.'
						}
					]
				}
			]
		}
	},
	{
		// One-way layer boundaries: shared -> features -> shell; client -> shared/generated only.
		// Generated wire types and shared motion tokens are allowed until relocated out of shell/.
		files: ['src/lib/shared/**/*.{ts,svelte}'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					patterns: [
						relativeImportsNameTheirExtension,
						{
							regex: '^(#lib|(\\.\\./)+)/?(features|shell|client)/(?!generated/)(?!.*motion)',
							message: 'src/lib/shared/ must not import from features/, shell/, or client/.'
						}
					]
				}
			]
		}
	},
	{
		files: ['src/lib/client/**/*.{ts,svelte}'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					patterns: [
						relativeImportsNameTheirExtension,
						{
							regex: '^(#lib|(\\.\\./)+)/?(features|shell)/',
							message: 'src/lib/client/ must not import from features/ or shell/.'
						}
					]
				}
			]
		}
	},
	{
		files: ['src/lib/features/**/*.{ts,svelte}'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					patterns: [relativeImportsNameTheirExtension, featuresStayClearOfShell]
				}
			]
		}
	},
	{
		// Mapping's layout code runs without the page around it. This reads direct imports;
		// `engine/boundary.spec.ts` follows the indirect ones.
		files: ['src/lib/features/mapping/{engine,solver,renderer}/**/*.ts'],
		ignores: ['**/*.spec.ts'],
		rules: {
			'no-restricted-imports': [
				'error',
				{
					patterns: [
						relativeImportsNameTheirExtension,
						featuresStayClearOfShell,
						{
							regex:
								'^svelte($|/)|\\.svelte(\\.(ts|js))?$|^\\$app/|^@tauri-apps/|^(#lib|\\.{1,2})/(.*/)?((paraglide|i18n)(/|\\.|$)|(client(?!/generated/)|shell|canvas)/)',
							message:
								"Mapping's layout code must not import the page: Svelte, $app/, Tauri, translations, client/ (other than generated/), shell/ or canvas/."
						}
					]
				}
			]
		}
	}
);
