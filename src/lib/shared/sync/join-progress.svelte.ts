export type JoinStep = 'invitation' | 'approval' | 'open' | 'done';

export type JoinProgress = ReturnType<typeof createJoinProgress>;

/**
 * Shared state for the join-through-completion flow so one shell-owned dialog can stay mounted
 * across Worksite activation without auto-polling or resending join on activation retry.
 */
export function createJoinProgress() {
	let open = $state(false);
	let replace = $state(false);
	let step = $state<JoinStep>('invitation');
	let targetWorksiteId = $state<string | null>(null);
	let activating = $state(false);
	let activationFailed = $state(false);
	let activationStartedFor = $state<string | null>(null);
	let runId = 0;

	function nextRunId(): number {
		runId += 1;
		return runId;
	}

	function isCurrentRun(token: number): boolean {
		return token === runId;
	}

	function reset() {
		runId += 1;
		step = 'invitation';
		targetWorksiteId = null;
		activating = false;
		activationFailed = false;
		activationStartedFor = null;
	}

	function beginOpen(options?: { replace?: boolean }) {
		reset();
		replace = options?.replace ?? false;
		open = true;
	}

	function close() {
		open = false;
		reset();
	}

	function enterApproval(token?: number) {
		if (token !== undefined && !isCurrentRun(token)) return;
		step = 'approval';
		activationFailed = false;
	}

	async function enterOpen(
		worksiteId: string,
		activate: (id: string) => Promise<void>,
		token?: number
	): Promise<boolean> {
		if (token !== undefined && !isCurrentRun(token)) return false;
		if (!worksiteId) return false;
		if (activationStartedFor === worksiteId) return true;
		const activeToken = token ?? runId;
		targetWorksiteId = worksiteId;
		step = 'open';
		activationFailed = false;
		activating = true;
		activationStartedFor = worksiteId;
		try {
			await activate(worksiteId);
			if (!isCurrentRun(activeToken)) return false;
			activating = false;
			return true;
		} catch {
			if (!isCurrentRun(activeToken)) return false;
			activating = false;
			activationFailed = true;
			return false;
		}
	}

	async function retryOpen(
		activate: (id: string) => Promise<void>,
		token?: number
	): Promise<boolean> {
		if (token !== undefined && !isCurrentRun(token)) return false;
		const id = targetWorksiteId;
		if (!id || activating) return false;
		const activeToken = token ?? runId;
		activating = true;
		activationFailed = false;
		activationStartedFor = id;
		try {
			await activate(id);
			if (!isCurrentRun(activeToken)) return false;
			activating = false;
			return true;
		} catch {
			if (!isCurrentRun(activeToken)) return false;
			activating = false;
			activationFailed = true;
			return false;
		}
	}

	function confirmLoaded(
		activeWorksiteId: string | undefined,
		loadedDatasetWorksiteId: string | undefined,
		token?: number
	): boolean {
		if (token !== undefined && !isCurrentRun(token)) return false;
		if (step !== 'open' || !targetWorksiteId || activating || activationFailed) return false;
		if (activeWorksiteId === targetWorksiteId && loadedDatasetWorksiteId === targetWorksiteId) {
			step = 'done';
			return true;
		}
		return false;
	}

	return {
		nextRunId,
		isCurrentRun,
		beginOpen,
		close,
		reset,
		enterApproval,
		enterOpen,
		retryOpen,
		confirmLoaded,
		get open() {
			return open;
		},
		set open(value: boolean) {
			if (!value) close();
			else open = true;
		},
		get replace() {
			return replace;
		},
		set replace(value: boolean) {
			replace = value;
		},
		get step() {
			return step;
		},
		get targetWorksiteId() {
			return targetWorksiteId;
		},
		get activating() {
			return activating;
		},
		get activationFailed() {
			return activationFailed;
		}
	};
}
