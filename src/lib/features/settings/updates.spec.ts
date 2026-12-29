import { describe, expect, it, vi } from 'vitest';
import { render } from 'svelte/server';
import { createUpdates, updatesContextKey, type UpdatesHost } from './updates.svelte.ts';
import UpdatesWell from './wells/updates-well.svelte';

function makeHost(overrides: Partial<UpdatesHost> = {}): UpdatesHost {
	return {
		enabled: () => true,
		isLocked: () => false,
		check: vi.fn().mockResolvedValue({ status: 'upToDate', currentVersion: '0.1.0' }),
		install: vi.fn().mockResolvedValue({ status: 'installed' }),
		onProgress: vi.fn().mockReturnValue(() => {}),
		confirmInstall: vi.fn(async (proceed) => {
			await proceed();
		}),
		...overrides
	};
}

describe('createUpdates', () => {
	it('runs a single quiet check on launch, stays silent on failure, and never downloads', async () => {
		const install = vi.fn();
		const check = vi.fn().mockRejectedValueOnce(new Error('offline'));
		const updates = createUpdates(makeHost({ check, install }));

		await updates.checkOnLaunch();
		expect(check).toHaveBeenCalledTimes(1);
		expect(install).not.toHaveBeenCalled();
		expect(updates.phase).toBe('idle');
		expect(updates.errorKind).toBeNull();
		expect(updates.hasUpdate).toBe(false);

		// Calling checkOnLaunch a second time is a no-op.
		await updates.checkOnLaunch();
		expect(check).toHaveBeenCalledTimes(1);
		updates.dispose();
	});

	it('sets hasUpdate on launch when an update is available without downloading', async () => {
		const install = vi.fn();
		const check = vi.fn().mockResolvedValue({
			status: 'available',
			currentVersion: '0.1.0',
			update: { version: '0.2.0', notes: 'Notes.', pubDate: '2026-12-29T00:00:00Z' }
		});
		const updates = createUpdates(makeHost({ check, install }));

		await updates.checkOnLaunch();
		expect(updates.hasUpdate).toBe(true);
		expect(updates.available?.version).toBe('0.2.0');
		expect(updates.phase).toBe('available');
		expect(install).not.toHaveBeenCalled();
		updates.dispose();
	});

	it('handles manual check states and ignores checks when locked or disabled', async () => {
		let locked = true;
		const check = vi.fn();
		const updates = createUpdates(makeHost({ isLocked: () => locked, check }));

		await updates.checkManually();
		expect(check).not.toHaveBeenCalled();

		locked = false;
		check.mockResolvedValueOnce({ status: 'upToDate', currentVersion: '0.1.0' });
		await updates.checkManually();
		expect(updates.phase).toBe('up-to-date');
		expect(updates.errorKind).toBeNull();

		check.mockResolvedValueOnce({ status: 'failed', code: 'update_check_failed' });
		await updates.checkManually();
		expect(updates.phase).toBe('failed');
		expect(updates.errorKind).toBe('check');
		updates.dispose();
	});

	it('asks unsaved-changes confirmation before downloading and surfaces each install failure', async () => {
		const install = vi.fn();
		let allowInstall = false;
		const confirmInstall = vi.fn(async (proceed: () => Promise<void>) => {
			if (allowInstall) await proceed();
		});
		const check = vi.fn().mockResolvedValue({
			status: 'available',
			currentVersion: '0.1.0',
			update: { version: '0.2.0', notes: 'Fixes.', pubDate: null }
		});
		const updates = createUpdates(makeHost({ check, install, confirmInstall }));
		await updates.checkManually();

		// Cancelling unsaved-changes confirmation stops before downloading.
		await updates.installAndRestart();
		expect(confirmInstall).toHaveBeenCalledTimes(1);
		expect(install).not.toHaveBeenCalled();
		expect(updates.phase).toBe('available');

		// Confirming runs install; signature, download, and safety-copy failures preserve available.
		allowInstall = true;
		install.mockResolvedValueOnce({ status: 'downloadFailed', code: 'update_signature_invalid' });
		await updates.installAndRestart();
		expect(updates.errorKind).toBe('signature');
		expect(updates.phase).toBe('available');

		install.mockResolvedValueOnce({
			status: 'safetyCopyFailed',
			code: 'update_safety_copy_failed'
		});
		await updates.installAndRestart();
		expect(updates.errorKind).toBe('safety_copy');
		expect(updates.phase).toBe('available');
		expect(updates.available?.version).toBe('0.2.0');
		updates.dispose();
	});
});

describe('UpdatesWell rendering', () => {
	it('renders plain-text release notes escaped and shows installed version and Install and restart', async () => {
		const check = vi.fn().mockResolvedValue({
			status: 'available',
			currentVersion: '0.1.0',
			update: {
				version: '0.2.0',
				notes: '<b>Not HTML</b> & <script>alert(1)</script>',
				pubDate: null
			}
		});
		const updates = createUpdates(makeHost({ check }));
		await updates.checkManually();

		const { body } = render(UpdatesWell, {
			props: {
				runtime: {
					value: {
						appVersion: '0.1.0',
						build: 'test',
						schemaVersion: 1,
						platform: 'macOS'
					},
					loading: false,
					error: null
				}
			},
			context: new Map([[updatesContextKey, updates]])
		});

		expect(body).toContain('0.1.0');
		expect(body).toContain('0.2.0');
		expect(body).toContain('Install and restart');
		expect(body).not.toContain('<script>alert(1)</script>');
		expect(body).toContain('&lt;script>alert(1)&lt;/script>');
		updates.dispose();
	});
});
