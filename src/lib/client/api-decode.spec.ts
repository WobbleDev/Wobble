import { describe, expect, it } from 'vitest';
import { defaultAppSettings } from '#lib/shared/app/app-settings.ts';
import { decodeSettings } from './api-decode.ts';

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
