import { appliedLocale } from '#lib/i18n/locale.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { ApiError, readErrorCode } from './api-error.ts';
import { isTauriTransport } from './transport.ts';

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
export type Saved<T> = { value: T; edit: number | null };

/** `call` for a save, which also answers the edit's number. */
export async function save<T>(
	action: string,
	input: unknown,
	options?: CallOptions
): Promise<Saved<T>> {
	const request = {
		action,
		input,
		worksite: options && 'worksite' in options ? options.worksite : readStoredActiveWorksiteId(),
		locale: appliedLocale()
	};
	const { status, reply } = isTauriTransport()
		? { status: undefined, reply: await invokeCall(request) }
		: await postCall(request);
	const failedHttp = status !== undefined && status >= 400;

	if (typeof reply === 'object' && reply !== null) {
		if ('value' in reply && !failedHttp) return reply as Saved<T>;
		const code = readErrorCode(reply);
		if (code !== undefined) {
			const message = 'message' in reply ? String(reply.message) : code;
			throw new ApiError(
				failedHttp ? status : undefined,
				message,
				code,
				'details' in reply ? reply.details : undefined
			);
		}
	}
	if (failedHttp) {
		const message =
			typeof reply === 'object' &&
			reply !== null &&
			'message' in reply &&
			typeof reply.message === 'string' &&
			reply.message.trim().length > 0
				? reply.message
				: `Request failed (HTTP ${status}).`;
		throw new ApiError(status, message);
	}
	throw new Error('Server returned an invalid response.');
}

async function invokeCall(request: object): Promise<unknown> {
	// Imported lazily, so the shim and the Playwright runs never load Tauri code.
	const { invoke } = await import('@tauri-apps/api/core');
	return invoke('call', { request });
}

async function postCall(request: object): Promise<{ status: number; reply: unknown }> {
	const response = await fetch('/call', {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify(request)
	});
	try {
		return { status: response.status, reply: await response.json() };
	} catch (error) {
		if (!response.ok) return { status: response.status, reply: null };
		throw new Error('Server returned an invalid response.', { cause: error });
	}
}
