import { decodeSafetyCopyPath } from '#lib/client/api-decode.ts';
import { decodeBootStatus } from '#lib/client/boot-api.ts';
import { decodeSyncAccount, decodeSyncReply, decodeSyncStatus } from '#lib/client/sync-api.ts';

type Decoder = (body: unknown, requestBody: unknown) => unknown;

/**
 * Each entry is `METHOD path-pattern` (`:name` is one segment) → the decoder that the client
 * function applies to the 2xx body. Calls that do not decode (`requestVoid`) or trust the
 * generated TypeScript type directly are not listed.
 */
const decoders: Record<string, Decoder> = {
	'GET /api/boot-status': (body) => decodeBootStatus(body),
	'GET /api/sync/status': (body) => decodeSyncStatus(body),
	'GET /api/sync/account': (body) => decodeSyncAccount(body),
	'POST /api/sync': (body) => decodeSyncReply(body),
	'POST /api/restore': (body) => decodeSafetyCopyPath(body),
	'POST /api/erase': (body) => decodeSafetyCopyPath(body)
};

export function decoderFor(method: string, path: string): Decoder | undefined {
	for (const [key, decoder] of Object.entries(decoders)) {
		const [keyMethod, pattern] = key.split(' ');
		const regex = new RegExp(`^${pattern.replace(/:[a-z]+/g, '[^/]+')}$`);
		if (keyMethod === method && regex.test(path)) return decoder;
	}

	return undefined;
}
