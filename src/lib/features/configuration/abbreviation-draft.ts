/**
 * Abbreviations while a Configuration is edited (ADR 0046). Pure: the core generates and
 * validates every form; this only decides what a row shows and what an edit does to the draft.
 */
import { ABBREVIATION_LIMIT, graphemeCount } from '#lib/shared/text/abbreviation.ts';
import type { AttributeAnswerDraft } from './attribute-draft.ts';

/** The text a row's Abbreviation field shows: the edited form, else the core's suggestion. */
export function shownAbbreviation(
	answer: AttributeAnswerDraft,
	suggestions: ReadonlyMap<string, string>
): string {
	if (answer.abbreviationOrigin === 'edited') return answer.abbreviation ?? '';
	return suggestions.get(answer.id) ?? answer.abbreviation ?? '';
}

function withoutAbbreviation(answer: AttributeAnswerDraft): AttributeAnswerDraft {
	const rest = { ...answer };
	delete rest.abbreviation;
	delete rest.abbreviationOrigin;
	return rest;
}

/** Typing edits the form; clearing it returns the value to a generated one. */
export function editAbbreviation(answer: AttributeAnswerDraft, text: string): AttributeAnswerDraft {
	if (!text.trim()) return withoutAbbreviation(answer);
	return { ...answer, abbreviation: text, abbreviationOrigin: 'edited' };
}

/** A rename regenerates a generated form (the core suggests the new one) and keeps an edited one. */
export function renameAnswerValue(
	answer: AttributeAnswerDraft,
	value: string
): AttributeAnswerDraft {
	const renamed = { ...answer, value };
	return answer.abbreviationOrigin === 'edited' ? renamed : withoutAbbreviation(renamed);
}

/** Whether an edited form is beyond the limit; Save waits until it fits. */
export function abbreviationTooLong(answer: AttributeAnswerDraft): boolean {
	return (
		answer.abbreviationOrigin === 'edited' &&
		graphemeCount((answer.abbreviation ?? '').trim()) > ABBREVIATION_LIMIT
	);
}

/**
 * Normalize an abbreviation form for advisory sibling collision comparison:
 * NFC, trimmed, and case-folded using en-US lowercasing for both interface languages.
 */
export function normalizeAbbreviationForMatch(text: string): string {
	return text.normalize('NFC').trim().toLocaleLowerCase('en-US');
}

/**
 * Find the first visible, nondeleted sibling answer (in display order) within the same
 * parent whose displayed form collides with `answer`'s displayed form. Excludes `answer.id`
 * and returns null when empty or unique.
 */
export function findAbbreviationCollision(
	answer: AttributeAnswerDraft,
	siblings: readonly AttributeAnswerDraft[],
	getShown: (candidate: AttributeAnswerDraft) => string
): AttributeAnswerDraft | null {
	const target = normalizeAbbreviationForMatch(getShown(answer));
	if (!target) return null;
	const parent = answer.parentId || undefined;
	for (const sibling of siblings) {
		if (sibling.id === answer.id || sibling.mergedInto) continue;
		if ((sibling.parentId || undefined) !== parent) continue;
		const other = normalizeAbbreviationForMatch(getShown(sibling));
		if (other && other === target) return sibling;
	}
	return null;
}
