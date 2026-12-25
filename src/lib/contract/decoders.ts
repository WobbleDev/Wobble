import { decodeDataFile, decodeSettings } from '#lib/client/api-decode.ts';
import { decodeAutoBackupStatus } from '#lib/client/auto-backup-api.ts';

type Decoder = (body: unknown, requestBody: unknown) => unknown;

/**
 * Each entry is `METHOD path-pattern` (`:name` is one segment) → the decoder that the client
 * function applies to the 2xx body. Calls that do not decode (`requestVoid`) or trust the
 * generated TypeScript type directly are not listed.
 */
const decoders: Record<string, Decoder> = {
	'GET /api/auto-backup': decodeAutoBackupStatus,
	'PUT /api/auto-backup': decodeAutoBackupStatus,
	'POST /api/auto-backup/run': decodeAutoBackupStatus,
	'GET /api/settings': (body) => decodeSettings(body),
	'PUT /api/settings': (body) => decodeSettings(body),
	'DELETE /api/settings': (body) => decodeSettings(body),
	'GET /api/data-file': (body) => decodeDataFile(body)
};

export function decoderFor(method: string, path: string): Decoder | undefined {
	for (const [key, decoder] of Object.entries(decoders)) {
		const [keyMethod, pattern] = key.split(' ');
		const regex = new RegExp(`^${pattern.replace(/:[a-z]+/g, '[^/]+')}$`);
		if (keyMethod === method && regex.test(path)) return decoder;
	}

	return undefined;
}
