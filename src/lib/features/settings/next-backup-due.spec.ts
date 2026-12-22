import { expect, it } from 'vitest';
import { nextBackupDue } from './next-backup-due.ts';

const active = {
	enabled: true,
	available: true,
	frequency: 'daily',
	lastBackupAt: '2026-05-10T13:00:00.000Z',
	failure: null
} as const;
const now = Date.parse(active.lastBackupAt);
it('reports the next eligible run and leaves the retry schedule to the core', () => {
	expect(nextBackupDue(active, now)).toBe('2026-05-11T13:00:00.000Z');
	expect(nextBackupDue({ ...active, frequency: 'weekly' }, now)).toBe('2026-05-17T13:00:00.000Z');
	expect(nextBackupDue(active, now + 86_400_000)).toBe('next-check');
	expect(nextBackupDue({ ...active, lastBackupAt: null }, now)).toBe('next-check');
	expect(nextBackupDue({ ...active, enabled: false }, now)).toBeNull();
	expect(
		nextBackupDue(
			{
				...active,
				failure: { at: active.lastBackupAt, code: 'auto_backup_failed', message: 'Failed' }
			},
			now
		)
	).toBeNull();
});
