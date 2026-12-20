import { describe, expect, it, vi } from 'vitest';
import { createJoinProgress } from './join-progress.svelte.ts';
import { createJoinDialogHost } from './join-dialog-host.svelte.ts';

function setup(initialActiveId = 'ws-source') {
	let activeId = initialActiveId;
	const progress = createJoinProgress();
	const restoreFocus = vi.fn();
	const host = createJoinDialogHost({
		activeWorksiteId: () => activeId,
		progress,
		restoreFocus
	});
	return {
		host,
		progress,
		restoreFocus,
		setActiveId(id: string) {
			activeId = id;
			host.handleActiveWorksiteChange(id);
		}
	};
}

describe('createJoinDialogHost', () => {
	it('accepts one active session at a time with monotonic IDs and ignores stale closes', () => {
		const { host, progress, restoreFocus } = setup('ws-a');
		const trigger = {} as HTMLElement;

		const first = host.request('join', trigger);
		expect(first).not.toBeNull();
		expect(first?.id).toBe(1);
		expect(first?.mode).toBe('join');
		expect(first?.sourceWorksiteId).toBe('ws-a');
		expect(progress.open).toBe(true);
		expect(progress.replace).toBe(false);

		// Second request while open is ignored.
		expect(host.request('replace', trigger)).toBeNull();
		expect(host.current?.id).toBe(1);
		expect(host.current?.mode).toBe('join');

		// Closing a stale ID is a no-op.
		expect(host.close(999)).toBe(false);
		expect(host.current?.id).toBe(1);

		expect(host.close(1)).toBe(true);
		expect(host.current).toBeNull();
		expect(progress.open).toBe(false);
		expect(restoreFocus).toHaveBeenCalledWith(trigger);

		// Reopening in ordinary join mode never inherits replace mode.
		const second = host.request('replace', trigger);
		expect(second?.id).toBe(2);
		expect(progress.replace).toBe(true);
		host.close(2);

		const third = host.request('join', trigger);
		expect(third?.id).toBe(3);
		expect(third?.mode).toBe('join');
		expect(progress.replace).toBe(false);
	});

	it('keeps session alive through activation to accepted target, then invalidates on leaving target', async () => {
		const { host, progress, setActiveId } = setup('ws-source');
		const session = host.request('join')!;
		const token = progress.nextRunId();

		let resolveActivate!: () => void;
		const activate = () =>
			new Promise<void>((resolve) => {
				resolveActivate = resolve;
			});

		const activation = progress.enterOpen('ws-target', activate, token);
		// Switching to the accepted target keeps the session alive.
		setActiveId('ws-target');
		expect(host.isCurrent(session.id)).toBe(true);

		resolveActivate();
		expect(await activation).toBe(true);
		expect(progress.confirmLoaded('ws-target', 'ws-target', token)).toBe(true);
		expect(progress.step).toBe('done');

		// Leaving target after arriving invalidates even when returning to source.
		setActiveId('ws-source');
		expect(host.current).toBeNull();
		expect(host.isCurrent(session.id)).toBe(false);
	});

	it('keeps same-ID reconnect valid and invalidates unrelated Worksite switches', async () => {
		const { host, progress, setActiveId } = setup('ws-source');
		const reconnect = host.request('replace')!;
		const token = progress.nextRunId();

		expect(await progress.enterOpen('ws-source', async () => {}, token)).toBe(true);
		setActiveId('ws-source');
		expect(host.isCurrent(reconnect.id)).toBe(true);

		// Unrelated switch closes without restoring focus to stale trigger.
		setActiveId('ws-other');
		expect(host.current).toBeNull();
		expect(progress.open).toBe(false);
	});

	it('prevents a stale reply from driving a reopened session to the same target ID', async () => {
		const { host, progress } = setup('ws-source');
		const first = host.request('join')!;
		const firstToken = progress.nextRunId();

		let rejectFirst!: (reason?: unknown) => void;
		const firstActivation = progress.enterOpen(
			'ws-same',
			() =>
				new Promise<void>((_, reject) => {
					rejectFirst = reject;
				}),
			firstToken
		);

		host.close(first.id);
		const second = host.request('join')!;
		const secondToken = progress.nextRunId();
		expect(second.id).toBe(first.id + 1);
		expect(progress.isCurrentRun(firstToken)).toBe(false);
		expect(progress.isCurrentRun(secondToken)).toBe(true);

		rejectFirst(new Error('late failure'));
		expect(await firstActivation).toBe(false);
		expect(progress.activationFailed).toBe(false);
		expect(host.isCurrent(second.id)).toBe(true);
	});

	it('does not reset newer session on stale disposal and clears session on host dispose', () => {
		const { host, progress, restoreFocus } = setup('ws-source');
		const session = host.request('join')!;
		host.dispose();

		expect(host.current).toBeNull();
		expect(host.isCurrent(session.id)).toBe(false);
		expect(progress.open).toBe(false);
		expect(host.request('join')).toBeNull();
		expect(restoreFocus).not.toHaveBeenCalled();
	});
});
