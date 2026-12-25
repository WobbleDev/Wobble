// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { ConfigurationPreview } from './ConfigurationPreview.ts';
import type { ConfigurationPreviewAbbreviation } from './ConfigurationPreviewAbbreviation.ts';
import type { ConfigurationProposal } from './ConfigurationProposal.ts';
import type { Language } from './Language.ts';
import type { MergeCommitted } from './MergeCommitted.ts';
import type { MergePreview } from './MergePreview.ts';
import type { MergeWorkers } from './MergeWorkers.ts';
import type { PreviewMerge } from './PreviewMerge.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveAttributes } from './SaveAttributes.ts';
import type { SaveConfiguration } from './SaveConfiguration.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { WorkerAttributeDefinition } from './WorkerAttributeDefinition.ts';

export const core = {
	listAgitations: (input: null) => call<Array<Agitation>>('listAgitations', input),
	addAgitation: (input: AddAgitation) => save<Agitation>('addAgitation', input),
	saveAgitations: (input: SaveAgitations) => save<Array<Agitation>>('saveAgitations', input),
	listLanguages: (input: null) => call<Array<Language>>('listLanguages', input),
	addLanguage: (input: AddLanguage) => save<Language>('addLanguage', input),
	saveLanguages: (input: SaveLanguages) => save<Array<Language>>('saveLanguages', input),
	saveAttributes: (input: SaveAttributes) =>
		save<Array<WorkerAttributeDefinition>>('saveAttributes', input),
	saveConfiguration: (input: SaveConfiguration) =>
		save<Array<WorkerAttributeDefinition>>('saveConfiguration', input),
	previewConfiguration: (input: ConfigurationProposal) =>
		call<ConfigurationPreview>('previewConfiguration', input),
	suggestAbbreviations: (input: ConfigurationProposal) =>
		call<Array<ConfigurationPreviewAbbreviation>>('suggestAbbreviations', input),
	previewMerge: (input: PreviewMerge) => call<MergePreview>('previewMerge', input),
	mergeWorkers: (input: MergeWorkers) => save<MergeCommitted>('mergeWorkers', input)
};
