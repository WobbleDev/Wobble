import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { AutoBackupStatus } from '#lib/client/generated/AutoBackupStatus.ts';
import { AUTO_BACKUP_CHECK_MS, createAutoBackup } from './auto-backup.svelte.ts';

const api = vi.hoisted(() => ({
	readAutoBackup: vi.fn(),
	runAutoBackup: vi.fn(),
	changeAutoBackup: vi.fn()
}));
vi.mock('#lib/client/generated/core.ts', () => ({ core: api }));

const off: AutoBackupStatus = {
	available: true,
	enabled: false,
	frequency: 'daily',
	lastBackupAt: null,
	failure: null
};
const on: AutoBackupStatus = { ...off, enabled: true };

beforeEach(() => {
	vi.useFakeTimers();
	for (const fn of Object.values(api)) fn.mockReset();
});
afterEach(() => vi.useRealTimers());

describe('the automatic backup keeper', () => {
	it('checks on start and every half hour until stopped, asking for a copy while it is on', async () => {
		api.readAutoBackup.mockResolvedValue(on);
		api.runAutoBackup.mockResolvedValue({ autoBackup: on, ran: true });
		const backup = createAutoBackup();
		const stop = backup.start();
		await vi.advanceTimersByTimeAsync(0);
		expect(api.runAutoBackup).toHaveBeenCalledTimes(1);
		expect(api.runAutoBackup).toHaveBeenLastCalledWith({ force: false });
		expect(backup.status).toEqual(on);

		await vi.advanceTimersByTimeAsync(AUTO_BACKUP_CHECK_MS);
		expect(api.runAutoBackup).toHaveBeenCalledTimes(2);

		stop();
		await vi.advanceTimersByTimeAsync(AUTO_BACKUP_CHECK_MS * 2);
		expect(api.runAutoBackup).toHaveBeenCalledTimes(2);
	});

	it('keeps a failed copy in the status and does not raise a request error for it', async () => {
		const failure = {
			at: '2026-01-02T03:04:05Z',
			code: 'auto_backup_failed',
			message: 'The automatic backup could not be written.'
		};
		api.readAutoBackup.mockResolvedValue(on);
		api.runAutoBackup.mockResolvedValue({ autoBackup: { ...on, failure }, ran: true });
		const backup = createAutoBackup();
		backup.start()();
		await vi.advanceTimersByTimeAsync(0);
		expect(backup.status?.failure).toEqual(failure);
		expect(backup.error).toBe('');
	});

	it('sends nothing but a read while it is off', async () => {
		api.readAutoBackup.mockResolvedValue(off);
		const backup = createAutoBackup();
		const stop = backup.start();
		await vi.advanceTimersByTimeAsync(AUTO_BACKUP_CHECK_MS);
		stop();
		expect(api.readAutoBackup).toHaveBeenCalledTimes(2);
		expect(api.runAutoBackup).not.toHaveBeenCalled();
		expect(backup.status).toEqual(off);
	});

	it('stays quiet when a background check cannot reach the core', async () => {
		api.readAutoBackup.mockRejectedValue(new Error('offline'));
		const backup = createAutoBackup();
		backup.start()();
		await vi.advanceTimersByTimeAsync(0);
		expect(backup.error).toBe('');
		expect(backup.status).toBeNull();
	});

	it('turning it on saves, then writes the first copy at once', async () => {
		api.changeAutoBackup.mockResolvedValue(on);
		api.runAutoBackup.mockResolvedValue({
			autoBackup: { ...on, lastBackupAt: '2026-01-02T03:04:05Z' },
			ran: true
		});
		const backup = createAutoBackup();
		await backup.change({ enabled: true });
		expect(api.changeAutoBackup).toHaveBeenCalledWith({ enabled: true });
		expect(api.runAutoBackup).toHaveBeenCalledWith({ force: false });
		expect(backup.status?.lastBackupAt).toBe('2026-01-02T03:04:05Z');
	});

	it('turning it off saves and does not run a copy', async () => {
		api.changeAutoBackup.mockResolvedValue(off);
		const backup = createAutoBackup();
		await backup.change({ enabled: false });
		expect(api.runAutoBackup).not.toHaveBeenCalled();
		expect(backup.status).toEqual(off);
	});

	it('Back up now forces a copy, and a refused change says so', async () => {
		api.runAutoBackup.mockResolvedValue({ autoBackup: on, ran: true });
		const backup = createAutoBackup();
		await backup.backUpNow();
		expect(api.runAutoBackup).toHaveBeenCalledWith({ force: true });

		api.changeAutoBackup.mockRejectedValue(new Error('refused'));
		await backup.change({ frequency: 'weekly' });
		expect(backup.error).not.toBe('');
		expect(backup.busy).toBe(false);
	});
});
