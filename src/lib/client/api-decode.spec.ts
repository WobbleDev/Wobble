import { describe, expect, it } from 'vitest';
import { defaultAppSettings } from '#lib/shared/app/app-settings.ts';
import { decodeImportResult, decodeSettings } from './api-decode.ts';

describe('decoding an import result', () => {
	it('reads the count with each source row against its created id, in order', () => {
		expect(
			decodeImportResult({
				imported: 2,
				created: [
					{ row: 2, id: 'w1' },
					{ row: 5, id: 'w2' }
				]
			})
		).toEqual({
			imported: 2,
			created: [
				{ row: 2, id: 'w1' },
				{ row: 5, id: 'w2' }
			]
		});
	});

	it('refuses a reply whose ids do not match its count', () => {
		expect(() => decodeImportResult({ imported: 2, created: [{ row: 2, id: 'w1' }] })).toThrow();
		expect(() => decodeImportResult({ imported: 1 })).toThrow();
	});
});

describe('decoding a settings result', () => {
	it('reads every registered setting', () => {
		const settings = { ...defaultAppSettings, theme: 'dark', density: 'compact' } as const;
		expect(decodeSettings({ settings })).toEqual(settings);
	});

	it('refuses a body that is not valid settings', () => {
		const invalidSettings = 'Settings response was invalid.';
		expect(() => decodeSettings({})).toThrow(invalidSettings);
		expect(() => decodeSettings({ settings: { ...defaultAppSettings, theme: 'sepia' } })).toThrow(
			invalidSettings
		);
		expect(() => decodeSettings({ settings: { theme: 'dark' } })).toThrow(invalidSettings);
		expect(() =>
			decodeSettings({ settings: { ...defaultAppSettings, increaseContrast: 'true' } })
		).toThrow(invalidSettings);
		expect(() => decodeSettings(null)).toThrow(invalidSettings);
	});
});
