import type { AutoBackupStatus } from '#lib/client/generated/AutoBackupStatus.ts';

/** Display the next eligibility time, not a promise that the app will be running.
 * The core owns the schedule and all retries after failure. */
export function nextBackupDue(status: AutoBackupStatus, now: number): string | null {
	if (!status.available || !status.enabled || status.failure) return null;
	if (!status.lastBackupAt) return 'next-check';
	const previous = Date.parse(status.lastBackupAt);
	if (!Number.isFinite(previous)) return null;
	const due = previous + (status.frequency === 'weekly' ? 7 : 1) * 86_400_000;
	return due <= now ? 'next-check' : new Date(due).toISOString();
}
