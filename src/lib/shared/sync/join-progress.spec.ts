import { describe, expect, it, vi } from 'vitest';
import { createJoinProgress } from './join-progress.svelte.ts';

describe('join progress', () => {
	it('starts activation once per target and confirms done only when active and loaded match', async () => {
		const progress = createJoinProgress();
		progress.beginOpen();
		const token = progress.nextRunId();
		const activate = vi.fn(async () => {});

		expect(await progress.enterOpen('ws-new', activate, token)).toBe(true);
		expect(await progress.enterOpen('ws-new', activate, token)).toBe(true);
		expect(activate).toHaveBeenCalledTimes(1);
		expect(progress.step).toBe('open');

		expect(progress.confirmLoaded('ws-new', 'ws-old')).toBe(false);
		expect(progress.step).toBe('open');
		expect(progress.confirmLoaded('ws-new', 'ws-new')).toBe(true);
		expect(progress.step).toBe('done');
	});

	it('retries opening after failure without losing target and ignores stale runs after close', async () => {
		const progress = createJoinProgress();
		progress.beginOpen();
		const staleToken = progress.nextRunId();
		const activate = vi
			.fn<() => Promise<void>>()
			.mockRejectedValueOnce(new Error('load failed'))
			.mockResolvedValueOnce(undefined);

		expect(await progress.enterOpen('ws-target', activate, staleToken)).toBe(false);
		expect(progress.activationFailed).toBe(true);
		expect(await progress.retryOpen(activate)).toBe(true);
		expect(progress.activationFailed).toBe(false);
		expect(activate).toHaveBeenCalledTimes(2);

		progress.close();
		expect(progress.open).toBe(false);
		expect(progress.targetWorksiteId).toBeNull();
		expect(progress.isCurrentRun(staleToken)).toBe(false);
		progress.enterApproval(staleToken);
		expect(progress.step).toBe('invitation');
		expect(await progress.enterOpen('ws-late', activate, staleToken)).toBe(false);
	});
});
