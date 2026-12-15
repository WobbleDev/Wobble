export type SearchableSection = { id: string; label: string; text: string };

const normalise = (value: string) =>
	value
		.normalize('NFD')
		.replace(/\p{Diacritic}/gu, '')
		.toLowerCase();

/**
 * The sections whose label or contents contain every word of the query, in page order.
 * An empty query matches all of them. Accents and case are ignored.
 */
export function matchSections<T extends SearchableSection>(query: string, sections: T[]): T[] {
	const words = normalise(query).split(/\s+/).filter(Boolean);
	if (words.length === 0) return sections;

	return sections.filter((section) => {
		const haystack = normalise(`${section.label} ${section.text}`);
		return words.every((word) => haystack.includes(word));
	});
}

/** Localized sync vocabulary: English and Latin American Spanish forms, accent-folded. */
const SYNC_TERMS = [
	'sync',
	'sincroniz',
	'invite',
	'invit',
	'device',
	'dispositiv',
	'dropbox',
	'relink',
	'vincular',
	'desvincular',
	'join',
	'unir',
	'unirse',
	'safety',
	'seguridad',
	'revoke',
	'revocar',
	'conflict',
	'conflicto',
	'reconnect',
	'reconectar'
];

const EXACT_SYNC_TERMS = new Set(['tor']);

/** True when a Settings search query asks about per-Worksite sync concepts. */
export function matchesSyncSignpost(query: string): boolean {
	const words = normalise(query).split(/\s+/).filter(Boolean);
	if (words.length === 0) return false;
	return words.some(
		(word) =>
			EXACT_SYNC_TERMS.has(word) ||
			SYNC_TERMS.some((term) => word.includes(term) || (word.length >= 3 && term.startsWith(word)))
	);
}
