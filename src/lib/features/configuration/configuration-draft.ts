/**
 * The unsaved Configuration draft: what counts as dirty, what is valid, and what a
 * save would send. Pure — no state and no requests.
 */
import { committeeGoalMaximum, committeeGoalMinimum } from '#lib/domain-vocabulary.ts';
import type { Agitation, Language, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import {
	fromWorkerAttributeDefinitions,
	toWorkerAttributeDefinition,
	toWorkerAttributeDefinitions,
	type AttributeDraft
} from './attribute-draft.ts';
import { m } from '#lib/paraglide/messages.js';
import { normalizeForMatch } from '#lib/shared/text/text.ts';
import { isAttributeValid } from './attribute-validation.ts';

/** The label field of a value list: Agitations use `text`, Languages use `name`, Attribute answers `value`. */
export type ValueLabelKey = 'text' | 'name' | 'value';

/**
 * One entry of an edited value list. A folded entry keeps its id and gets `mergedInto` set to
 * the surviving entry's id; it stays in the draft (and in the Save payload) until Save.
 */
export type MergeMark = { mergedInto?: string };

export type ValueEntry<K extends ValueLabelKey> = { id: string } & MergeMark & Record<K, string>;

/** Result of checking proposed label text against the rest of its list. */
export type ValueTextCheck =
	{ status: 'ok' } | { status: 'blank' } | { status: 'duplicate'; survivorId: string };

/** Everything the configuration editor's dirty and save decisions read, as plain values. */
export type ConfigurationDraft = {
	worksiteName: string;
	savedWorksiteName: string;
	draftCommitteeGoal: string;
	savedCommitteeGoal: number;
	draftAttributes: readonly AttributeDraft[];
	savedConfiguration: readonly WorkerAttributeDefinition[];
	draftAgitations: readonly ValueEntry<'text'>[];
	savedAgitations: readonly Agitation[];
	draftLanguages: readonly ValueEntry<'name'>[];
	savedLanguages: readonly Language[];
	addFormOpen: boolean;
	newAgitationText: string;
	newLanguageName: string;
};

export type ConfigurationDirtyState = {
	name: boolean;
	committeeGoal: boolean;
	attributes: boolean;
	agitations: boolean;
	languages: boolean;
	/** Human labels for the dirty sections, in the order they are shown. */
	sections: string[];
};

/** The error shown for a raw committee coverage goal field, or an empty string when it is valid. */
export function getCommitteeGoalError(value: string): string {
	const trimmed = value.trim();
	if (!trimmed) return m.configuration_committee_required();
	if (!/^\d+$/.test(trimmed)) return m.configuration_committee_whole_number();

	const target = Number(trimmed);
	if (target < committeeGoalMinimum || target > committeeGoalMaximum) {
		return m.configuration_committee_whole_number();
	}

	return '';
}

/** The draft's attributes in saved shape, shared so the dirty check and save plan stay in lockstep. */
function currentConfiguration(draft: ConfigurationDraft): WorkerAttributeDefinition[] {
	return toWorkerAttributeDefinitions(draft.draftAttributes);
}

/** The entries that still exist after Save: folded entries are gone, and only what remains is kept. */
export function visibleValues<T extends { id: string } & MergeMark>(list: readonly T[]): T[] {
	return list.filter((entry) => !entry.mergedInto);
}

/**
 * Returns a sorted copy of the visible values using Intl.Collator with sort usage
 * and accent sensitivity on trimmed NFC text, breaking ties by stable id.
 * Original order, text, ids, and merge records are never mutated.
 */
export function sortVisibleValues<K extends ValueLabelKey, T extends ValueEntry<K>>(
	list: readonly T[],
	key: K,
	locale: string
): T[] {
	const collator = new Intl.Collator(locale, { usage: 'sort', sensitivity: 'accent' });
	return visibleValues(list).sort((a, b) => {
		const cmp = collator.compare(a[key].normalize('NFC').trim(), b[key].normalize('NFC').trim());
		return cmp !== 0 ? cmp : a.id.localeCompare(b.id);
	});
}

/**
 * The visible entry, other than `id` itself, whose label matches `text` case-insensitively
 * after trimming. Folded entries never match: their text no longer names anything.
 */
export function findDuplicateValue<K extends ValueLabelKey, T extends ValueEntry<K>>(
	list: readonly T[],
	key: K,
	id: string | null,
	text: string
): T | undefined {
	const wanted = normalizeForMatch(text);
	return visibleValues(list).find(
		(entry) => entry.id !== id && normalizeForMatch(entry[key]) === wanted
	);
}

/** Whether proposed text can be applied to an entry, or would fold into another one. */
export function checkValueText<K extends ValueLabelKey, T extends ValueEntry<K>>(
	list: readonly T[],
	key: K,
	id: string | null,
	text: string
): ValueTextCheck {
	if (!text.trim()) return { status: 'blank' };
	const match = findDuplicateValue(list, key, id, text);
	return match ? { status: 'duplicate', survivorId: match.id } : { status: 'ok' };
}

/** Renames the entry with this id. Blank or duplicate text leaves the list unchanged. */
export function renameValue<K extends ValueLabelKey, T extends ValueEntry<K>>(
	list: readonly T[],
	key: K,
	id: string,
	text: string
): T[] {
	if (checkValueText(list, key, id, text).status !== 'ok') return [...list];
	const label = text.trim();
	return list.map((entry) => (entry.id === id ? { ...entry, [key]: label } : entry));
}

/**
 * Folds the entry `foldedId` into the visible entry `survivorId`. The folded entry stays in the
 * list marked with `mergedInto` so Save can remap its Workers; the survivor keeps its position.
 */
export function mergeValue<T extends { id: string } & MergeMark>(
	list: readonly T[],
	foldedId: string,
	survivorId: string
): T[] {
	const visibleIds = new Set(visibleValues(list).map((entry) => entry.id));
	if (foldedId === survivorId || !visibleIds.has(foldedId) || !visibleIds.has(survivorId)) {
		return [...list];
	}
	return list.map((entry) =>
		entry.id === foldedId ? { ...entry, mergedInto: survivorId } : entry
	);
}

/**
 * Removes the entry with this id, and any entry folded into it: removing a survivor removes what
 * was merged into it. Removal is what Save reads as "omit the entry".
 */
export function removeValue<T extends { id: string } & MergeMark>(
	list: readonly T[],
	id: string
): T[] {
	return list.filter((entry) => entry.id !== id && entry.mergedInto !== id);
}

/**
 * Moves the entry with this id one place up or down. Ids, labels and parent links stay
 * put; only the configured order changes. The ends and an unknown id leave the list as is.
 */
export function moveValue<T extends { id: string }>(
	list: readonly T[],
	id: string,
	direction: -1 | 1
): T[] {
	const index = list.findIndex((entry) => entry.id === id);
	const next = index + direction;
	if (index < 0 || next < 0 || next >= list.length) return [...list];
	const moved = [...list];
	[moved[index], moved[next]] = [moved[next], moved[index]];
	return moved;
}

/** Exchanges the labels of two visible entries by identity; ids and positions stay put. */
export function swapValues<K extends ValueLabelKey, T extends ValueEntry<K>>(
	list: readonly T[],
	key: K,
	firstId: string,
	secondId: string
): T[] {
	const first = visibleValues(list).find((entry) => entry.id === firstId);
	const second = visibleValues(list).find((entry) => entry.id === secondId);
	if (!first || !second || first.id === second.id) return [...list];
	const firstLabel = first[key];
	const secondLabel = second[key];
	return list.map((entry) => {
		if (entry.id === firstId) return { ...entry, [key]: secondLabel };
		if (entry.id === secondId) return { ...entry, [key]: firstLabel };
		return entry;
	});
}

/** Whether a value list differs from its saved form, comparing ids, labels and merges. */
function valuesChanged<K extends ValueLabelKey>(
	draft: readonly ValueEntry<K>[],
	saved: readonly ValueEntry<K>[],
	key: K
): boolean {
	const shape = (list: readonly ValueEntry<K>[]) =>
		list.map((entry) => [entry.id, entry[key], entry.mergedInto ?? null]);
	return JSON.stringify(shape(draft)) !== JSON.stringify(shape(saved));
}

/** Which sections differ from what was last saved, and the labels used to report them. */
export function getDirtyState(draft: ConfigurationDraft): ConfigurationDirtyState {
	const name = draft.worksiteName.trim() !== draft.savedWorksiteName;
	const committeeGoal = draft.draftCommitteeGoal.trim() !== String(draft.savedCommitteeGoal);
	const attributes =
		JSON.stringify(currentConfiguration(draft)) !== JSON.stringify(draft.savedConfiguration);
	const agitations = valuesChanged(draft.draftAgitations, draft.savedAgitations, 'text');
	const languages = valuesChanged(draft.draftLanguages, draft.savedLanguages, 'name');

	return {
		name,
		committeeGoal,
		attributes,
		agitations,
		languages,
		sections: [
			name ? String(m.configuration_dirty_worksite_name()) : '',
			committeeGoal ? String(m.configuration_dirty_committee_goal()) : '',
			attributes
				? String(m.configuration_dirty_attributes({ count: draft.draftAttributes.length }))
				: '',
			agitations ? String(m.configuration_dirty_agitations()) : '',
			languages ? String(m.configuration_dirty_languages()) : ''
		].filter((section) => section !== '')
	};
}

/** Whether the attribute editor can be persisted: no half-finished form, every attribute valid. */
export function canPersistAttributes(draft: ConfigurationDraft): boolean {
	return (
		!draft.addFormOpen &&
		draft.draftAttributes.every((attribute) => isAttributeValid(attribute, draft.draftAttributes))
	);
}

/** Why the attribute editor cannot be persisted, naming the attribute; empty when it can. */
export function attributeSaveBlockReason(draft: ConfigurationDraft): string {
	if (draft.addFormOpen) return String(m.configuration_save_blocked_add_form());
	for (const attribute of draft.draftAttributes) {
		if (isAttributeValid(attribute, draft.draftAttributes)) continue;
		const name = attribute.name.trim() || String(m.configuration_save_blocked_unnamed());
		if (attribute.newOption.trim() || attribute.newOptionError) {
			return String(m.configuration_save_blocked_option({ attribute: name }));
		}
		return String(m.configuration_save_blocked_invalid({ attribute: name }));
	}
	return '';
}

/** Whether anything is pending: a dirty section or an unfinished add form. */
export function hasUnsavedDraft(draft: ConfigurationDraft): boolean {
	const dirty = getDirtyState(draft);
	return (
		dirty.name ||
		dirty.committeeGoal ||
		dirty.attributes ||
		dirty.agitations ||
		dirty.languages ||
		draft.addFormOpen ||
		draft.draftAttributes.some((attribute) => Boolean(attribute.newOption.trim())) ||
		Boolean(draft.newAgitationText.trim()) ||
		Boolean(draft.newLanguageName.trim())
	);
}

/** A dirty worksite name may only be saved when it is not empty. */
export function canSaveWorksiteName(draft: ConfigurationDraft): boolean {
	return !getDirtyState(draft).name || Boolean(draft.worksiteName.trim());
}

/** A dirty committee goal may only be saved when it is a whole number from 1 to 100. */
function canSaveCommitteeGoal(draft: ConfigurationDraft): boolean {
	return !getDirtyState(draft).committeeGoal || !getCommitteeGoalError(draft.draftCommitteeGoal);
}

/** Whether "Save all" may run: something is dirty and nothing invalid is in the way. */
export function canSave(draft: ConfigurationDraft): boolean {
	const dirty = getDirtyState(draft);
	return (
		dirty.sections.length > 0 &&
		(!dirty.attributes || canPersistAttributes(draft)) &&
		canSaveWorksiteName(draft) &&
		canSaveCommitteeGoal(draft)
	);
}

export type ConfigurationSavePlan = {
	worksiteName: { dirty: boolean; snapshot: string };
	committeeGoal: { dirty: boolean; snapshot: number };
	attributes: { dirty: boolean; snapshot: WorkerAttributeDefinition[] };
	agitations: { dirty: boolean; snapshot: ValueEntry<'text'>[] };
	languages: { dirty: boolean; snapshot: ValueEntry<'name'>[] };
};

/**
 * Plans a "Save all" run: which sections to send and the frozen snapshots to send.
 * The snapshots are fresh copies, so edits made while a save is in flight stay dirty.
 */
export function planConfigurationSave(draft: ConfigurationDraft): ConfigurationSavePlan {
	const dirty = getDirtyState(draft);

	return {
		worksiteName: { dirty: dirty.name, snapshot: draft.worksiteName.trim() },
		committeeGoal: {
			dirty: dirty.committeeGoal,
			snapshot: Number(draft.draftCommitteeGoal.trim())
		},
		attributes: {
			dirty: dirty.attributes,
			snapshot: currentConfiguration(draft)
		},
		agitations: {
			dirty: dirty.agitations,
			snapshot: draft.draftAgitations.map((agitation) => ({ ...agitation }))
		},
		languages: {
			dirty: dirty.languages,
			snapshot: draft.draftLanguages.map((language) => ({ ...language }))
		}
	};
}

/**
 * Merges stored Attributes that arrived from another device into the current draft,
 * taking additions, removals, renames, Type changes, new values and reorders while
 * keeping every unsaved edit. Returns null when nothing changed.
 */
export function mergeStoredAttributes(
	savedConfiguration: readonly WorkerAttributeDefinition[],
	draftAttributes: readonly AttributeDraft[],
	stored: readonly WorkerAttributeDefinition[]
): { saved: WorkerAttributeDefinition[]; draft: AttributeDraft[] } | null {
	const incomingDrafts = fromWorkerAttributeDefinitions(stored);
	const incomingSaved = toWorkerAttributeDefinitions(incomingDrafts);
	const incomingDraftById = new Map(incomingDrafts.map((attribute) => [attribute.id, attribute]));
	const incomingSavedById = new Map(incomingSaved.map((attribute) => [attribute.id, attribute]));
	const savedById = new Map(savedConfiguration.map((attribute) => [attribute.id, attribute]));
	const draftById = new Map(draftAttributes.map((attribute) => [attribute.id, attribute]));
	const allDraftAnswerIds = new Set(
		draftAttributes.flatMap((attribute) => attribute.answers.map((answer) => answer.id))
	);

	const removed = new Set(
		savedConfiguration
			.filter((saved) => {
				if (incomingSavedById.has(saved.id)) return false;
				const draft = draftById.get(saved.id);
				return (
					!draft ||
					(!draft.newOption.trim() &&
						JSON.stringify(toWorkerAttributeDefinition(draft)) === JSON.stringify(saved))
				);
			})
			.map((saved) => saved.id)
	);

	const added = incomingDrafts.filter(({ id }) => !savedById.has(id) && !draftById.has(id));

	const keptRemovedSaved = savedConfiguration.filter(
		({ id }) => !incomingSavedById.has(id) && !removed.has(id)
	);
	const nextSaved = [...keptRemovedSaved, ...incomingSaved];

	const mergedDrafts: AttributeDraft[] = [];
	for (const draft of draftAttributes) {
		if (removed.has(draft.id)) continue;
		const saved = savedById.get(draft.id);
		const incoming = incomingDraftById.get(draft.id);
		const incomingNorm = incomingSavedById.get(draft.id);
		if (saved && incoming && incomingNorm) {
			mergedDrafts.push(
				mergeStoredAttribute(saved, draft, incoming, incomingNorm, allDraftAnswerIds)
			);
		} else {
			mergedDrafts.push(draft);
		}
	}

	const survivingStoredIds = new Set(
		mergedDrafts
			.filter(({ id }) => savedById.has(id) && incomingSavedById.has(id))
			.map(({ id }) => id)
	);
	const savedOrder = savedConfiguration
		.filter(({ id }) => survivingStoredIds.has(id))
		.map(({ id }) => id);
	const draftOrder = mergedDrafts
		.filter(({ id }) => survivingStoredIds.has(id))
		.map(({ id }) => id);
	const userReordered = JSON.stringify(draftOrder) !== JSON.stringify(savedOrder);
	const hasNonStored = mergedDrafts.some(({ id }) => !incomingSavedById.has(id));

	let nextDraft: AttributeDraft[];
	if (!userReordered && !hasNonStored) {
		const byId = new Map([...mergedDrafts, ...added].map((attribute) => [attribute.id, attribute]));
		nextDraft = incomingDrafts
			.map(({ id }) => byId.get(id))
			.filter((attribute): attribute is AttributeDraft => attribute !== undefined);
	} else if (!userReordered) {
		const byId = new Map(mergedDrafts.map((attribute) => [attribute.id, attribute]));
		const orderedSurviving = incomingDrafts
			.filter(({ id }) => survivingStoredIds.has(id))
			.map(({ id }) => byId.get(id)!);
		let cursor = 0;
		nextDraft = [
			...mergedDrafts.map((attribute) =>
				survivingStoredIds.has(attribute.id) ? orderedSurviving[cursor++] : attribute
			),
			...added
		];
	} else {
		nextDraft = [...mergedDrafts, ...added];
	}

	if (
		JSON.stringify(nextSaved) === JSON.stringify(savedConfiguration) &&
		JSON.stringify(nextDraft) === JSON.stringify(draftAttributes)
	) {
		return null;
	}
	return { saved: nextSaved, draft: nextDraft };
}

function mergeStoredAttribute(
	saved: WorkerAttributeDefinition,
	draft: AttributeDraft,
	incoming: AttributeDraft,
	incomingSaved: WorkerAttributeDefinition,
	allDraftAnswerIds: ReadonlySet<string>
): AttributeDraft {
	if (JSON.stringify(incomingSaved) === JSON.stringify(saved)) return draft;
	const draftSaved = toWorkerAttributeDefinition(draft);
	if (JSON.stringify(draftSaved) === JSON.stringify(saved)) {
		return {
			...incoming,
			newOption: draft.newOption,
			newOptionError: draft.newOptionError,
			removalError: draft.removalError,
			moveError: draft.moveError
		};
	}

	const name = draft.name.trim() === saved.name ? incoming.name : draft.name;
	const type = draft.type === saved.kind ? incoming.type : draft.type;
	let answers = draft.answers;

	if (JSON.stringify(draftSaved.answers) === JSON.stringify(saved.answers)) {
		answers = incoming.answers;
	} else if (JSON.stringify(incomingSaved.answers) !== JSON.stringify(saved.answers)) {
		const savedById = new Map(saved.answers.map((answer) => [answer.id, answer]));
		const draftSavedById = new Map(draftSaved.answers.map((answer) => [answer.id, answer]));
		const incomingById = new Map(incoming.answers.map((answer) => [answer.id, answer]));

		const merged = draft.answers.flatMap((answer) => {
			const prev = savedById.get(answer.id);
			if (!prev) return [answer];
			const normalized = draftSavedById.get(answer.id);
			const unedited = JSON.stringify(normalized) === JSON.stringify(prev);
			const next = incomingById.get(answer.id);
			if (!next) {
				const referenced = draft.answers.some(
					(other) => other.parentId === answer.id || other.mergedInto === answer.id
				);
				return unedited && !referenced ? [] : [answer];
			}
			return [unedited ? { ...next } : answer];
		});

		for (const next of incoming.answers) {
			if (savedById.has(next.id) || allDraftAnswerIds.has(next.id)) continue;
			if (!next.parentId || merged.some((a) => a.id === next.parentId && !a.mergedInto)) {
				merged.push({ ...next });
			}
		}

		const survivingIds = new Set(
			merged
				.filter((answer) => savedById.has(answer.id) && incomingById.has(answer.id))
				.map((answer) => answer.id)
		);
		const savedOrder = saved.answers
			.filter((answer) => survivingIds.has(answer.id))
			.map((answer) => answer.id);
		const draftOrder = merged
			.filter((answer) => survivingIds.has(answer.id))
			.map((answer) => answer.id);
		if (JSON.stringify(draftOrder) === JSON.stringify(savedOrder)) {
			const byId = new Map(merged.map((answer) => [answer.id, answer]));
			const ordered = incoming.answers
				.filter((answer) => survivingIds.has(answer.id))
				.map((answer) => byId.get(answer.id)!);
			let cursor = 0;
			answers = merged.map((answer) => (survivingIds.has(answer.id) ? ordered[cursor++] : answer));
		} else {
			answers = merged;
		}
	}

	return { ...draft, name, type, answers };
}

/**
 * Merges stored Agitations or Languages that arrived from another device into the current
 * draft list, taking remote additions, removals and renames while keeping unsaved edits.
 * Returns null when nothing changed.
 */
export function mergeStoredValueList<K extends 'text' | 'name'>(
	saved: readonly ({ id: string } & Record<K, string>)[],
	draft: readonly ValueEntry<K>[],
	stored: readonly ({ id: string } & Record<K, string>)[],
	field: K
): { saved: ({ id: string } & Record<K, string>)[]; draft: ValueEntry<K>[] } | null {
	const storedById = new Map(stored.map((entry) => [entry.id, entry]));
	const savedById = new Map(saved.map((entry) => [entry.id, entry]));
	const draftById = new Map(draft.map((entry) => [entry.id, entry]));

	const removed = new Set(
		saved
			.filter((entry) => {
				if (storedById.has(entry.id)) return false;
				const current = draftById.get(entry.id);
				return (
					!current ||
					(!current.mergedInto &&
						current[field].trim() === entry[field] &&
						!draft.some((other) => other.mergedInto === entry.id))
				);
			})
			.map((entry) => entry.id)
	);

	const keptRemovedSaved = saved.filter(
		(entry) => !storedById.has(entry.id) && !removed.has(entry.id)
	);
	const nextSaved = [
		...keptRemovedSaved,
		...stored.map(
			(entry) =>
				({ id: entry.id, [field]: entry[field].trim() }) as { id: string } & Record<K, string>
		)
	];

	const unifiedLocalIds = new Map<string, { id: string } & Record<K, string>>();
	const added: ValueEntry<K>[] = [];
	for (const entry of stored) {
		if (savedById.has(entry.id) || draftById.has(entry.id)) continue;
		const localSame = draft.find(
			(current) =>
				!savedById.has(current.id) &&
				!current.mergedInto &&
				!unifiedLocalIds.has(current.id) &&
				normalizeForMatch(current[field]) === normalizeForMatch(entry[field])
		);
		if (localSame) {
			unifiedLocalIds.set(localSame.id, { id: entry.id, [field]: entry[field] } as {
				id: string;
			} & Record<K, string>);
		} else {
			added.push({ id: entry.id, [field]: entry[field] } as ValueEntry<K>);
		}
	}

	const nextDraft: ValueEntry<K>[] = [];
	for (const current of draft) {
		if (removed.has(current.id)) continue;
		const unified = unifiedLocalIds.get(current.id);
		if (unified) {
			nextDraft.push(unified);
			continue;
		}
		const prev = savedById.get(current.id);
		const incoming = storedById.get(current.id);
		if (prev && incoming && !current.mergedInto && current[field].trim() === prev[field]) {
			nextDraft.push({ ...current, [field]: incoming[field] });
		} else {
			nextDraft.push(current);
		}
	}
	nextDraft.push(...added);

	if (
		JSON.stringify(nextSaved) === JSON.stringify(saved) &&
		JSON.stringify(nextDraft) === JSON.stringify(draft)
	) {
		return null;
	}
	return { saved: nextSaved, draft: nextDraft };
}
