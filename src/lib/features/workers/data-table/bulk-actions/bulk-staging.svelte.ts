import type { Language, Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { heldCategoryAnswerId, heldTagAnswerIds, holdsAnswer } from '../../answers.ts';
import { bulkValueState } from './bulk-actions.ts';
import {
	nextMultiPreviewAction,
	previewBaselineKey,
	type MultiPreviewAction
} from './bulk-preview.ts';

/** A sentinel no RadioItem carries, so a mixed Category checks none of them. */
export const MIXED = '__mixed__';

/** 4.18: Staged bulk change proposal (one value at a time). Zero writes happen before Apply. */
type StagedChange =
	| {
			kind: 'language';
			language: Language;
			action: Exclude<MultiPreviewAction, 'none'>;
			baselineKey: string;
	  }
	| {
			kind: 'tag';
			attribute: WorkerAttributeDefinition;
			answerId: string;
			action: Exclude<MultiPreviewAction, 'none'>;
			baselineKey: string;
	  }
	| {
			kind: 'category';
			attribute: WorkerAttributeDefinition;
			answerId: string;
			baselineKey: string;
	  };

type BulkStagingHost = {
	selected: () => readonly Worker[];
	attributes: () => readonly WorkerAttributeDefinition[];
};

export function createBulkStaging(host: BulkStagingHost) {
	let staged = $state<StagedChange | null>(null);

	function clearStaged() {
		staged = null;
	}

	function currentBaselineKey(kind: StagedChange['kind'], id: string): string {
		const selected = host.selected();
		const ids = selected.map((worker) => worker.id);
		if (kind === 'language') {
			return previewBaselineKey(
				ids,
				selected.map((worker) => (worker.languages.includes(id) ? '1' : '0'))
			);
		}
		const attribute = host.attributes().find((entry) => entry.id === id);
		if (!attribute) return previewBaselineKey(ids, []);
		if (kind === 'category') {
			return previewBaselineKey(
				ids,
				selected.map((worker) => heldCategoryAnswerId(worker, attribute))
			);
		}
		return previewBaselineKey(
			ids,
			selected.map((worker) => heldTagAnswerIds(worker, attribute).join(','))
		);
	}

	const stagedIsStale = $derived.by(() => {
		if (!staged) return false;
		const id = staged.kind === 'language' ? staged.language.id : staged.attribute.id;
		return currentBaselineKey(staged.kind, id) !== staged.baselineKey;
	});

	function languageState(language: Language) {
		return bulkValueState(host.selected(), (worker) => worker.languages.includes(language.id));
	}

	/** Whether every, some or none of the selection holds one answer, by its id. */
	function tagState(attribute: WorkerAttributeDefinition, answerId: string) {
		return bulkValueState(host.selected(), (worker) => holdsAnswer(worker, attribute, answerId));
	}

	function stageLanguage(language: Language) {
		const state = languageState(language);
		const currentAction: MultiPreviewAction =
			staged?.kind === 'language' && staged.language.id === language.id ? staged.action : 'none';
		const nextAction = nextMultiPreviewAction(state, currentAction);
		if (nextAction === 'none') {
			clearStaged();
			return;
		}
		staged = {
			kind: 'language',
			language,
			action: nextAction,
			baselineKey: currentBaselineKey('language', language.id)
		};
	}

	function stageTag(attribute: WorkerAttributeDefinition, answerId: string) {
		const state = tagState(attribute, answerId);
		const currentAction: MultiPreviewAction =
			staged?.kind === 'tag' && staged.attribute.id === attribute.id && staged.answerId === answerId
				? staged.action
				: 'none';
		const nextAction = nextMultiPreviewAction(state, currentAction);
		if (nextAction === 'none') {
			clearStaged();
			return;
		}
		staged = {
			kind: 'tag',
			attribute,
			answerId,
			action: nextAction,
			baselineKey: currentBaselineKey('tag', attribute.id)
		};
	}

	function stageCategory(attribute: WorkerAttributeDefinition, answerId: string) {
		if (answerId === MIXED) return;
		const held = host.selected().map((worker) => heldCategoryAnswerId(worker, attribute));
		if (!held.some((value) => value !== answerId)) {
			clearStaged();
			return;
		}
		staged = {
			kind: 'category',
			attribute,
			answerId,
			baselineKey: currentBaselineKey('category', attribute.id)
		};
	}

	return {
		get choice() {
			return staged;
		},
		get isStale() {
			return stagedIsStale;
		},
		clear: clearStaged,
		languageState,
		tagState,
		chooseLanguage: stageLanguage,
		chooseTag: stageTag,
		chooseCategory: stageCategory
	};
}
