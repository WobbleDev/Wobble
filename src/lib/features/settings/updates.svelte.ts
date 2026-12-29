import type {
	AvailableUpdate,
	UpdateCheckReply,
	UpdateInstallReply,
	UpdateProgress
} from '#lib/client/updates.ts';

export const updatesContextKey = Symbol('updates');

export type UpdatePhase =
	'idle' | 'checking' | 'up-to-date' | 'available' | 'downloading' | 'failed';

export type UpdateErrorKind = 'check' | 'download' | 'signature' | 'safety_copy' | 'install';

export interface UpdatesHost {
	enabled: () => boolean;
	isLocked: () => boolean;
	check: () => Promise<UpdateCheckReply>;
	install: (expectedVersion: string) => Promise<UpdateInstallReply>;
	onProgress: (callback: (progress: UpdateProgress) => void) => () => void;
	confirmInstall: (proceed: () => Promise<void>) => Promise<void>;
}

/**
 * Owns the app's update state: one quiet check at launch, manual checks from Settings,
 * and the 5-step install flow (unsaved-changes confirmation before downloading).
 */
export function createUpdates(host: UpdatesHost) {
	let phase = $state<UpdatePhase>('idle');
	let available = $state<AvailableUpdate | null>(null);
	let progress = $state<UpdateProgress | null>(null);
	let errorKind = $state<UpdateErrorKind | null>(null);
	let launchChecked = false;
	let stopProgress: (() => void) | null = null;

	function clearProgressListener() {
		stopProgress?.();
		stopProgress = null;
	}

	async function checkOnLaunch(): Promise<void> {
		if (launchChecked || !host.enabled() || host.isLocked()) return;
		launchChecked = true;
		try {
			const reply = await host.check();
			if (host.isLocked()) return;
			if (reply.status === 'available') {
				available = reply.update;
				phase = 'available';
				errorKind = null;
			}
		} catch {
			/* Launch check failures are completely silent. */
		}
	}

	async function checkManually(): Promise<void> {
		if (!host.enabled() || host.isLocked() || phase === 'checking' || phase === 'downloading') {
			return;
		}
		phase = 'checking';
		errorKind = null;
		progress = null;
		try {
			const reply = await host.check();
			if (host.isLocked() || reply.status === 'ignored' || reply.status === 'disabled') {
				phase = available ? 'available' : 'idle';
				return;
			}
			if (reply.status === 'available') {
				available = reply.update;
				phase = 'available';
			} else if (reply.status === 'upToDate') {
				available = null;
				phase = 'up-to-date';
			} else {
				phase = available ? 'available' : 'failed';
				errorKind = 'check';
			}
		} catch {
			phase = available ? 'available' : 'failed';
			errorKind = 'check';
		}
	}

	async function installAndRestart(): Promise<void> {
		const target = available;
		if (
			!target ||
			!host.enabled() ||
			host.isLocked() ||
			phase === 'checking' ||
			phase === 'downloading'
		) {
			return;
		}
		await host.confirmInstall(async () => {
			if (!host.enabled() || host.isLocked()) return;
			phase = 'downloading';
			errorKind = null;
			progress = null;
			clearProgressListener();
			stopProgress = host.onProgress((next) => {
				progress = next;
			});
			try {
				const reply = await host.install(target.version);
				if (reply.status === 'downloadFailed') {
					phase = 'available';
					errorKind = reply.code === 'update_signature_invalid' ? 'signature' : 'download';
				} else if (reply.status === 'safetyCopyFailed') {
					phase = 'available';
					errorKind = 'safety_copy';
				} else if (reply.status === 'installFailedRestarted') {
					phase = 'available';
					errorKind = 'install';
				} else if (reply.status === 'noUpdate') {
					available = null;
					phase = 'idle';
				} else if (reply.status === 'ignored') {
					phase = available ? 'available' : 'idle';
				}
			} catch {
				phase = 'available';
				errorKind = 'download';
			} finally {
				clearProgressListener();
				progress = null;
			}
		});
	}

	return {
		get enabled() {
			return host.enabled();
		},
		get phase() {
			return phase;
		},
		get available() {
			return available;
		},
		get hasUpdate() {
			return available !== null;
		},
		get progress() {
			return progress;
		},
		get errorKind() {
			return errorKind;
		},
		get busy() {
			return phase === 'checking' || phase === 'downloading';
		},
		checkOnLaunch,
		checkManually,
		installAndRestart,
		dispose() {
			clearProgressListener();
		}
	};
}

export type Updates = ReturnType<typeof createUpdates>;
