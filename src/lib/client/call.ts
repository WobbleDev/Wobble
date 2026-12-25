import { appliedLocale } from '#lib/i18n/locale.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { ApiError, readErrorCode } from './api-error.ts';

let desktop = false;

/**
 * Looks for the desktop shell's internals, so that the same build calls the core over IPC
 * inside it and over `fetch` everywhere else. With an argument it sets the answer directly,
 * which the specs use.
 */
export function initTransport(next?: 'http' | 'tauri'): void {
	if (next !== undefined) desktop = next === 'tauri';
	else if (typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window) desktop = true;
}

/**
 * Whether this session is inside the desktop shell. The shell is the only place that can
 * ask the operating system for a file path, so the controls that need one ask this first.
 */
export function isTauriTransport(): boolean {
	return desktop;
}

/** The number the core gave a saved edit, which Undo takes; null when nothing changed. */
export type EditNumber = number | null;

/** Whether an untrusted value is an object with keys. */
export function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** `worksite` names another Worksite than the remembered one; null names none. */
export type CallOptions = { worksite?: string | null };

/**
 * Runs one action of the core: over the `call` command in the desktop shell, and over
 * `POST /call` on the dev shim. The typed list of actions is `generated/core.ts`.
 *
 * A refusal or failure throws an `ApiError` with the core's code and message.
 */
export async function call<T>(action: string, input: unknown, options?: CallOptions): Promise<T> {
	return (await save<T>(action, input, options)).value;
}

/** What a save answers: its value, and the number Undo takes, or null if there is no Undo. */
export type Saved<T> = { value: T; edit: EditNumber };

/** `call` for a save, which also answers the edit's number. */
export async function save<T>(
	action: string,
	input: unknown,
	options?: CallOptions
): Promise<Saved<T>> {
	const request = {
		action,
		input,
		worksite: options?.worksite === undefined ? readStoredActiveWorksiteId() : options.worksite,
		locale: appliedLocale()
	};
	const reply = isTauriTransport() ? await invokeCall(request) : await postCall(request);

	if (typeof reply === 'object' && reply !== null) {
		if ('value' in reply) return reply as Saved<T>;
		const code = readErrorCode(reply);
		if (code !== undefined) {
			const message = 'message' in reply ? String(reply.message) : code;
			throw new ApiError(message, code, 'details' in reply ? reply.details : undefined);
		}
	}
	throw new Error('Server returned an invalid response.');
}

async function invokeCall(request: object): Promise<unknown> {
	// Imported lazily, so the shim and the Playwright runs never load Tauri code.
	const { invoke } = await import('@tauri-apps/api/core');
	return invoke('call', { request });
}

async function postCall(request: object): Promise<unknown> {
	const response = await fetch('/call', {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify(request)
	});
	try {
		return await response.json();
	} catch (error) {
		throw new Error('Server returned an invalid response.', { cause: error });
	}
}
