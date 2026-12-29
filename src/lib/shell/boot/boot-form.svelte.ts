import { recoveryPathFromError } from '#lib/client/data-api.ts';
import { ApiError } from '#lib/client/api-error.ts';
import type { BootStatus } from '#lib/client/generated/BootStatus.ts';
import type { TouchIdFailure, TouchIdOutcome } from '#lib/shared/app/app-lock.svelte.ts';

export type BootFailure =
	'required' | 'confirm' | 'wrong' | 'recovery' | 'too-old' | 'too-new' | 'failed';

const FAILURE_BY_CODE: Record<string, BootFailure> = {
	boot_wrong_key: 'wrong',
	database_recovery_required: 'recovery',
	database_version_too_old: 'too-old',
	database_version_too_new: 'too-new'
};

export function createBootForm(
	initial: BootStatus,
	host: {
		create: (passphrase: string, confirm: string) => Promise<BootStatus>;
		unlock: (passphrase: string, confirm?: string) => Promise<BootStatus>;
		unlockApp?: (passphrase: string) => Promise<BootStatus>;
		touchIdUnlock?: () => Promise<{ outcome: TouchIdOutcome; status: BootStatus | null }>;
		refresh: () => Promise<BootStatus>;
		opened: () => Promise<void>;
	}
) {
	let status = $state(initial);
	let passphrase = $state('');
	let confirm = $state('');
	let busy = $state(false);
	let failure = $state<BootFailure | null>(null);
	let touchIdFailure = $state<TouchIdFailure | null>(null);
	let recoveryPath = $state('');
	return {
		get recoveryPath() {
			return recoveryPath;
		},
		async continueOpen() {
			if (busy || status.state !== 'open') return;
			busy = true;
			failure = null;
			touchIdFailure = null;
			try {
				await host.opened();
			} catch {
				failure = 'failed';
			} finally {
				busy = false;
			}
		},
		get status() {
			return status;
		},
		sync(next: BootStatus) {
			status = next;
		},
		get passphrase() {
			return passphrase;
		},
		set passphrase(value: string) {
			passphrase = value;
		},
		get confirm() {
			return confirm;
		},
		set confirm(value: string) {
			confirm = value;
		},
		get busy() {
			return busy;
		},
		get failure() {
			return failure;
		},
		get touchIdFailure() {
			return touchIdFailure;
		},
		async unlockWithTouchId(): Promise<boolean> {
			if (
				busy ||
				status.state !== 'locked' ||
				status.firstRun ||
				status.legacyPlaintext ||
				!host.touchIdUnlock
			) {
				return false;
			}
			failure = null;
			touchIdFailure = null;
			recoveryPath = '';
			busy = true;
			try {
				const result = await host.touchIdUnlock();
				if (result.outcome === 'unlocked' && result.status?.state === 'open') {
					status = result.status;
					await host.opened();
					return true;
				}
				touchIdFailure = result.outcome === 'unlocked' ? 'unavailable' : result.outcome;
				return false;
			} catch {
				touchIdFailure = 'unavailable';
				return false;
			} finally {
				busy = false;
			}
		},
		async submit() {
			if (busy || status.state !== 'locked') return;
			const submitted = passphrase;
			const confirmation = confirm;
			failure = null;
			touchIdFailure = null;
			recoveryPath = '';
			if (!submitted.trim() || submitted.includes('\0')) {
				passphrase = '';
				confirm = '';
				failure = 'required';
				return;
			}
			const newCredential = status.firstRun || status.legacyPlaintext;
			if (newCredential && submitted !== confirmation) {
				// Keep the credential the reader already entered; clearing it too would make a
				// confirmation typo retype both fields.
				confirm = '';
				failure = 'confirm';
				return;
			}
			passphrase = '';
			confirm = '';
			busy = true;
			try {
				status = status.firstRun
					? await host.create(submitted, confirmation)
					: status.appLocked && host.unlockApp
						? await host.unlockApp(submitted)
						: await host.unlock(submitted, newCredential ? confirmation : undefined);
				if (status.state === 'open' && status.conversion === undefined) await host.opened();
				else if (status.state === 'open') recoveryPath = status.conversion?.recoveryPath ?? '';
				else failure = 'recovery';
			} catch (error) {
				recoveryPath = recoveryPathFromError(error) ?? '';
				failure = (error instanceof ApiError && FAILURE_BY_CODE[error.code ?? '']) || 'failed';
				try {
					status = await host.refresh();
				} catch {
					/* Keep the last validated boot state. */
				}
			} finally {
				busy = false;
			}
		}
	};
}
