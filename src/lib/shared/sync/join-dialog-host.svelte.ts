import type { JoinProgress } from './join-progress.svelte.ts';

export type JoinDialogMode = 'join' | 'replace';

export type JoinDialogSession = {
	readonly id: number;
	readonly mode: JoinDialogMode;
	readonly sourceWorksiteId: string;
	readonly returnTarget: HTMLElement | null;
};

export const joinDialogHostKey = Symbol('join-dialog-host');
export type JoinDialogHost = ReturnType<typeof createJoinDialogHost>;

/**
 * Shell-owned session host for the single JoinWorksiteDialog mount so one
 * dialog instance survives Worksite activation without losing progress or
 * allowing late replies from a dismissed or superseded session to apply.
 */
export function createJoinDialogHost(deps: {
	activeWorksiteId: () => string;
	progress: JoinProgress;
	restoreFocus?: (trigger: HTMLElement | null) => void;
}) {
	let session = $state.raw<JoinDialogSession | null>(null);
	let nextId = 0;
	let arrivedAtTarget = false;
	let disposed = false;

	function request(mode: JoinDialogMode, trigger?: HTMLElement | null): JoinDialogSession | null {
		if (disposed || session !== null) return null;
		const id = ++nextId;
		const created: JoinDialogSession = {
			id,
			mode,
			sourceWorksiteId: deps.activeWorksiteId(),
			returnTarget: trigger ?? null
		};
		arrivedAtTarget = false;
		deps.progress.beginOpen({ replace: mode === 'replace' });
		session = created;
		return created;
	}

	function close(sessionId: number, options?: { restoreFocus?: boolean }): boolean {
		if (session === null || session.id !== sessionId) return false;
		const returnTarget = session.returnTarget;
		session = null;
		arrivedAtTarget = false;
		deps.progress.close();
		if (!disposed && options?.restoreFocus !== false) {
			deps.restoreFocus?.(returnTarget);
		}
		return true;
	}

	function isCurrent(sessionId: number): boolean {
		return !disposed && session !== null && session.id === sessionId;
	}

	function handleActiveWorksiteChange(nextActiveId: string) {
		if (!session) return;
		const target = deps.progress.targetWorksiteId;
		if (target !== null) {
			if (nextActiveId === target) {
				arrivedAtTarget = true;
				return;
			}
			if (arrivedAtTarget || nextActiveId !== session.sourceWorksiteId) {
				close(session.id, { restoreFocus: false });
			}
			return;
		}
		if (nextActiveId !== session.sourceWorksiteId) {
			close(session.id, { restoreFocus: false });
		}
	}

	function dispose() {
		disposed = true;
		session = null;
		arrivedAtTarget = false;
		deps.progress.close();
	}

	return {
		request,
		close,
		isCurrent,
		handleActiveWorksiteChange,
		dispose,
		get current() {
			return session;
		}
	};
}
