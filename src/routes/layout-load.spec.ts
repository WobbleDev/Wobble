import { describe, expect, it, vi } from 'vitest';

const { cacheLanguage, accepted } = vi.hoisted(() => ({
	cacheLanguage: vi.fn(),
	accepted: vi.fn()
}));
vi.mock('#lib/i18n/language-cache.ts', () => ({ cacheLanguage }));
vi.mock('#lib/shell/active-worksite.ts', () => ({
	activeWorksite: { load: accepted, reset: vi.fn() }
}));
vi.mock('#lib/client/generated/core.ts', () => ({
	core: { bootStatus: async () => ({ state: 'open' }) }
}));
vi.mock('#lib/client/transport.ts', () => ({ initApiTransport: () => {} }));
vi.mock('#lib/client/tauri-window.ts', () => ({ showWindowAfterFirstPaint: async () => {} }));
vi.mock('#lib/i18n/locale.ts', () => ({
	applyAppLocale: (locale: string) => locale,
	isSupportedLocale: () => true,
	launchLocale: () => 'en',
	readPreferredLanguages: () => ['en']
}));

const { load } = await import('./+layout.ts');
const run = () => load({} as Parameters<typeof load>[0]);

describe('the next-launch language hint', () => {
	it('is written once for each dataset read, not again when a reload returns the same one', async () => {
		const first = { settings: { language: 'system' } };
		accepted.mockResolvedValue(first);
		await run();
		// Settings can save a new language, and write the hint, without reading the dataset.
		// The next reload still returns the old snapshot, which must not write it back.
		await run();
		expect(cacheLanguage.mock.calls).toEqual([['system', 'en']]);

		accepted.mockResolvedValue({ settings: { language: 'es-419' } });
		await run();
		expect(cacheLanguage.mock.calls).toEqual([
			['system', 'en'],
			['es-419', 'en']
		]);
	});
});
