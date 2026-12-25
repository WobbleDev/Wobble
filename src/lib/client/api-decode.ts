export function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Narrows a successful restore or erase body to the safety copy it wrote. */
export function decodeSafetyCopyPath(value: unknown): string {
	const path = isRecord(value) ? value.safetyCopyPath : undefined;
	if (typeof path !== 'string' || path.length === 0) {
		throw new Error('Server returned an invalid safety copy path.');
	}

	return path;
}
