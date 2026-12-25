/**
 * Takes what another device saved into the open Configuration draft. Each list is compared
 * with the one the page last took: what the person has not touched follows the stored list,
 * and what they have edited stays as they left it. Pure.
 */
import type { AttributeAnswer, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { normalizeForMatch } from '#lib/shared/text/text.ts';
import {
	fromWorkerAttributeDefinitions,
	toWorkerAttributeDefinition,
	type AttributeAnswerDraft,
	type AttributeDraft
} from './attribute-draft.ts';
import { isAnswerInSubtree } from './attribute-validation.ts';
import type { MergeMark, ValueEntry } from './configuration-draft.ts';

type Entry = { id: string; parentId?: string } & MergeMark;

const byId = <T extends { id: string }>(list: readonly T[]) =>
	new Map(list.map((entry) => [entry.id, entry]));
const same = (one: unknown, other: unknown) => JSON.stringify(one) === JSON.stringify(other);

/**
 * The draft of one list after the stored list changed from `saved` to `stored`.
 * - An entry removed elsewhere goes, unless `edited` or another entry still needs it. One that
 *   is merged here goes too: there is nothing left to merge.
 * - An entry both devices have goes through `combine`.
 * - The person's own order wins if they changed it; otherwise the stored order does.
 */
function mergeList<T extends Entry>(
	saved: readonly { id: string }[],
	draft: readonly T[],
	stored: readonly T[],
	rules: { edited: (entry: T) => boolean; combine: (entry: T, now: T) => T }
): T[] {
	const [before, mine, now] = [byId(saved), byId(draft), byId(stored)];
	const merged = byId([...stored, ...draft]);
	for (const [id, entry] of mine) {
		const next = now.get(id);
		if (next && before.has(id)) merged.set(id, rules.combine(entry, next));
	}

	const kept = new Set<string>();
	const keep = (id: string | undefined) => {
		const entry = id === undefined ? undefined : merged.get(id);
		if (!entry || kept.has(entry.id)) return;
		kept.add(entry.id);
		keep(entry.parentId);
		keep(entry.mergedInto);
	};
	for (const [id, entry] of mine) {
		if (now.has(id) || !before.has(id) || rules.edited(entry)) keep(id);
	}
	for (const id of now.keys()) if (!before.has(id)) keep(id);

	const common = (list: readonly { id: string }[]) =>
		list.map(({ id }) => id).filter((id) => before.has(id) && mine.has(id) && now.has(id));
	const [lead, rest] = same(common(draft), common(saved)) ? [stored, draft] : [draft, stored];
	const order = lead.map(({ id }) => id).filter((id) => kept.has(id));
	let previous = '';
	for (const { id } of rest) {
		if (!kept.has(id)) continue;
		if (!order.includes(id)) order.splice(order.indexOf(previous) + 1, 0, id);
		previous = id;
	}
	return order.map((id) => merged.get(id)!);
}

/** Gives a value both devices added the stored id, so it is one value and not two. */
function shareAdded<T extends Entry>(
	saved: readonly { id: string }[],
	draft: readonly T[],
	stored: readonly T[],
	label: (entry: T) => string
): T[] {
	const known = byId([...saved, ...draft]);
	const before = byId(saved);
	const arrived = stored.filter(({ id }) => !known.has(id));
	const shared = new Map<string, string>();
	for (const entry of draft) {
		if (before.has(entry.id) || entry.mergedInto) continue;
		const twin = arrived.find((candidate) => label(candidate) === label(entry));
		if (twin) shared.set(entry.id, twin.id);
	}
	if (!shared.size) return [...draft];
	const storedId = (id: string) => shared.get(id) ?? id;
	return draft.map((entry) => ({
		...entry,
		id: storedId(entry.id),
		...(entry.parentId ? { parentId: storedId(entry.parentId) } : {}),
		...(entry.mergedInto ? { mergedInto: storedId(entry.mergedInto) } : {})
	}));
}

/** The Agitation or Language draft after another device changed the stored list. */
export function takeStoredValues<K extends 'text' | 'name'>(
	saved: readonly ValueEntry<K>[],
	draft: readonly ValueEntry<K>[],
	stored: readonly ValueEntry<K>[],
	field: K
): ValueEntry<K>[] {
	const before = byId(saved);
	const renamed = (entry: ValueEntry<K>) => entry[field] !== before.get(entry.id)?.[field];
	return mergeList(
		saved,
		shareAdded(saved, draft, stored, (entry) => normalizeForMatch(entry[field])),
		stored,
		{
			edited: (entry) => !entry.mergedInto && renamed(entry),
			combine: (entry, now) => (renamed(entry) ? entry : { ...entry, [field]: now[field] })
		}
	);
}

/** The Attribute drafts after another device changed the stored Attributes. */
export function takeStoredAttributes(
	saved: readonly WorkerAttributeDefinition[],
	draft: readonly AttributeDraft[],
	stored: readonly WorkerAttributeDefinition[]
): AttributeDraft[] {
	const before = byId(saved);
	const homes = new Map(saved.flatMap(({ id, answers }) => answers.map((a) => [a.id, id])));
	const savedAnswers = byId(saved.flatMap(({ answers }) => answers));
	// A value the person edited or moved to another Attribute stays where they have it, even if
	// the other device moved it too: a value is in one Attribute only.
	const held = new Map(
		draft.flatMap((attribute) =>
			toWorkerAttributeDefinition(attribute)
				.answers.filter(
					(answer) =>
						homes.get(answer.id) !== attribute.id || !same(answer, savedAnswers.get(answer.id))
				)
				.map((answer) => [answer.id, attribute.id])
		)
	);

	return mergeList(saved, draft, fromWorkerAttributeDefinitions(stored), {
		edited: (attribute) =>
			Boolean(attribute.newOption.trim()) ||
			!same(toWorkerAttributeDefinition(attribute), before.get(attribute.id)),
		combine: (attribute, now) => {
			const { name, kind, answers } = before.get(attribute.id)!;
			return {
				...attribute,
				name: attribute.name.trim() === name ? now.name : attribute.name,
				type: attribute.type === kind ? now.type : attribute.type,
				answers: takeStoredAnswers(
					answers,
					attribute,
					now.answers.filter(({ id }) => (held.get(id) ?? attribute.id) === attribute.id)
				)
			};
		}
	});
}

/** The fields of an answer that are edited one at a time; a Short form goes with its origin. */
const answerFields: (keyof AttributeAnswer)[][] = [
	['value'],
	['parentId'],
	['mode'],
	['abbreviation', 'abbreviationOrigin']
];

function takeStoredAnswers(
	saved: readonly AttributeAnswer[],
	attribute: AttributeDraft,
	stored: readonly AttributeAnswerDraft[]
): AttributeAnswerDraft[] {
	const before = byId(saved);
	// As it would be saved, so that a generated Short form does not count as an edit.
	const mine = byId(toWorkerAttributeDefinition(attribute).answers);
	const folded = new Map(attribute.answers.map((answer) => [answer.id, answer.mergedInto]));
	const survivor = (id: string): string => {
		const into = folded.get(id);
		return into ? survivor(into) : id;
	};
	// A value placed elsewhere under one that is merged here goes with it.
	const placed = stored.map((answer) =>
		answer.parentId ? { ...answer, parentId: survivor(answer.parentId) } : answer
	);
	const draft = shareAdded(saved, attribute.answers, placed, (answer) =>
		JSON.stringify([answer.parentId ?? '', normalizeForMatch(answer.value)])
	);

	const merged = mergeList(saved, draft, placed, {
		edited: (answer) => !answer.mergedInto && !same(mine.get(answer.id), before.get(answer.id)),
		combine: (answer, now) => {
			const [was, is] = [before.get(answer.id)!, mine.get(answer.id)!];
			const next = { ...answer };
			for (const fields of answerFields) {
				if (fields.some((field) => is[field] !== was[field])) continue;
				for (const field of fields) Object.assign(next, { [field]: now[field] });
			}
			// The Short form generated for the old name does not describe a new one.
			if (next.value !== now.value && next.abbreviationOrigin === 'generated') {
				delete next.abbreviation;
				delete next.abbreviationOrigin;
			}
			return next;
		}
	});

	// Two moves can put each value under the other: the stored place then holds. A value whose
	// parent has gone to another Attribute stands on its own.
	const now = byId(placed);
	const ids = byId(merged);
	for (const [index, answer] of merged.entries()) {
		if (!answer.parentId) continue;
		if (ids.has(answer.parentId) && !isAnswerInSubtree(merged, answer.parentId, answer.id))
			continue;
		const parentId = now.get(answer.id)?.parentId;
		merged[index] = { ...answer, parentId: parentId && ids.has(parentId) ? parentId : undefined };
	}
	return merged;
}
