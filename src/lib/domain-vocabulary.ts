import type { AssessmentOption } from '#lib/client/generated/AssessmentOption.ts';
import type { StoredAnswer } from '#lib/client/generated/StoredAnswer.ts';
import type { Worker } from '#lib/client/generated/Worker.ts';
import type { WorkerAttributeDefinition as WireWorkerAttributeDefinition } from '#lib/client/generated/WorkerAttributeDefinition.ts';
import type { WorkerAttributeKind } from '#lib/client/generated/WorkerAttributeKind.ts';
import type { WorkerNote } from '#lib/client/generated/WorkerNote.ts';

/** A Worker's answer to one Attribute, as the answer id(s) it holds (ADR 0030). */
export type WorkerAttributeValue = string | string[];
export type WorkerAttributeValues = Record<string, WorkerAttributeValue>;

/** Whether a Worker holds one branch or several of a group of values (ADR 0043). */
export type { SelectMode } from '#lib/client/generated/SelectMode.ts';

/**
 * One Attribute answer as the UI sees it: its stable id (ADR 0030) and its label. An answer
 * with sub-values may carry its own `mode` for them; without one it follows the Attribute.
 */
export type AttributeAnswer = Omit<StoredAnswer, 'mergedInto'>;

export type { AssessmentOption } from '#lib/client/generated/AssessmentOption.ts';

export const assessmentOptions = [
	'Unassessed',
	'Leader',
	'Activist',
	'Supporter',
	'Disengaged',
	'Hostile'
] as const satisfies readonly AssessmentOption[];

/** The assessments a Worker can be placed in, in scale order: every option but Unassessed. */
export const assessedOptions = assessmentOptions.filter(
	(option): option is Exclude<AssessmentOption, 'Unassessed'> => option !== 'Unassessed'
);

export type { WorkerNote } from '#lib/client/generated/WorkerNote.ts';

export type { Agitation } from '#lib/client/generated/Agitation.ts';

export type { Language } from '#lib/client/generated/Language.ts';

export type { Worksite } from '#lib/client/generated/Worksite.ts';

export type { SavedView } from '#lib/client/generated/SavedView.ts';
export type { SavedViewKind } from '#lib/client/generated/SavedViewKind.ts';
export type { SavedViewSnapshot } from '#lib/client/generated/SavedViewSnapshot.ts';
export type { SavedViewWorkers } from '#lib/client/generated/SavedViewWorkers.ts';
export type { SavedViewMapping } from '#lib/client/generated/SavedViewMapping.ts';
export type { SavedViewPopulation } from '#lib/client/generated/SavedViewPopulation.ts';

/** The Committee coverage goal: workers per Leader, a whole number in these bounds. */
export const committeeGoalMinimum = 1;
export const committeeGoalMaximum = 100;

export type { Worker } from '#lib/client/generated/Worker.ts';
export type { WorkerUpdate } from '#lib/client/generated/WorkerUpdate.ts';

/**
 * The Worker's free-text fields, which the record panel writes one at a time. The one
 * list of them on this side of the client boundary (Rust's `WorkerTextField` is the other).
 */
export const workerTextFields = ['name', 'email', 'phone'] as const;
export type WorkerTextField = (typeof workerTextFields)[number];

/** What a caller sends to add a Note: the core mints the id, `timestamp` and `editedAt`. */
export type WorkerNoteInput = Pick<WorkerNote, 'text'>;

/**
 * An in-place Note edit. `editedAt` is sent only by an Undo, to put back the
 * earlier edit time exactly (`null` for a Note never edited before).
 */
export type WorkerNoteEdit = WorkerNoteInput & { id: string; editedAt?: string | null };

export type WorkerImportContact = Pick<Worker, 'name'> & Partial<Pick<Worker, 'email' | 'phone'>>;

export type { WorkerAttributeKind } from '#lib/client/generated/WorkerAttributeKind.ts';

export type WorkerAttributeDefinition = Omit<WireWorkerAttributeDefinition, 'options'> & {
	/** The answers the Attribute accepts, in list order, each with its stable id (ADR 0030). */
	answers: AttributeAnswer[];
};

type AttributeHolder = { attributes: WorkerAttributeValues };

/**
 * Reads the one answer a Category holds, refusing anything that is not a string.
 * The holder is `{ attributes }`, so a Worker and a WorkerUpdate both satisfy it.
 */
export function categoryValue(holder: AttributeHolder, attributeId: string): string {
	const value = holder.attributes[attributeId];
	if (typeof value !== 'string') {
		throw new Error(`Category value for "${attributeId}" is invalid.`);
	}
	return value;
}

/** Reads the answers a Tag holds, refusing anything that is not an array. */
export function tagValues(holder: AttributeHolder, attributeId: string): string[] {
	const value = holder.attributes[attributeId];
	if (!Array.isArray(value)) {
		throw new Error(`Tag values for "${attributeId}" are invalid.`);
	}
	return value;
}

/**
 * The Configuration preview contract: a read-only report of what a
 * proposed Save all would change. The core owns the arithmetic and the stable ids; the UI
 * resolves current labels from those ids.
 */
export type { ConfigurationPreviewTotals } from '#lib/client/generated/ConfigurationPreviewTotals.ts';

export type { AttributeMoveImpact } from '#lib/client/generated/AttributeMoveImpact.ts';

export type { RemovedAnswerHolder } from '#lib/client/generated/RemovedAnswerHolder.ts';

export type { RemovedAnswerImpact } from '#lib/client/generated/RemovedAnswerImpact.ts';

export type { CardinalitySurface } from '#lib/client/generated/CardinalitySurface.ts';

export type { ConfigurationPreview } from '#lib/client/generated/ConfigurationPreview.ts';

export type { ConfigurationPreviewAbbreviation } from '#lib/client/generated/ConfigurationPreviewAbbreviation.ts';

export type { ConfigurationResolutions } from '#lib/client/generated/ConfigurationResolutions.ts';

/** The empty answer for one kind: a blank Category, or a Tag with nothing chosen. */
export function emptyValue(kind: WorkerAttributeKind): WorkerAttributeValue {
	return kind === 'category' ? '' : [];
}

import type { SyncMode } from './client/generated/SyncMode.ts';
import type { LifecycleState } from './client/generated/LifecycleState.ts';
export const syncModes = [
	'off',
	'always_available_dropbox',
	'direct_arti'
] as const satisfies readonly SyncMode[];
export const syncLifecycle = [
	'active',
	'disconnected_after_restore',
	'needs_relink',
	'peer_conflict_halted',
	'revoked'
] as const satisfies readonly LifecycleState[];
