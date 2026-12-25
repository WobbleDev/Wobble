// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save, type CallOptions } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { BootStatus } from './BootStatus.ts';
import type { ChangePassphrase } from './ChangePassphrase.ts';
import type { ChangeView } from './ChangeView.ts';
import type { ConfigurationPreview } from './ConfigurationPreview.ts';
import type { ConfigurationPreviewAbbreviation } from './ConfigurationPreviewAbbreviation.ts';
import type { ConfigurationProposal } from './ConfigurationProposal.ts';
import type { CreateData } from './CreateData.ts';
import type { CreateView } from './CreateView.ts';
import type { DeleteDraft } from './DeleteDraft.ts';
import type { DeleteView } from './DeleteView.ts';
import type { Erase } from './Erase.ts';
import type { EraseReceipt } from './EraseReceipt.ts';
import type { Language } from './Language.ts';
import type { MergeCommitted } from './MergeCommitted.ts';
import type { MergePreview } from './MergePreview.ts';
import type { MergeWorkers } from './MergeWorkers.ts';
import type { PreviewMerge } from './PreviewMerge.ts';
import type { ReadDraft } from './ReadDraft.ts';
import type { Restore } from './Restore.ts';
import type { SafetyCopyReceipt } from './SafetyCopyReceipt.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveAttributes } from './SaveAttributes.ts';
import type { SaveConfiguration } from './SaveConfiguration.ts';
import type { SaveDraft } from './SaveDraft.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SavedView } from './SavedView.ts';
import type { SyncAccount } from './SyncAccount.ts';
import type { SyncCommand } from './SyncCommand.ts';
import type { SyncReply } from './SyncReply.ts';
import type { SyncStatus } from './SyncStatus.ts';
import type { Unlock } from './Unlock.ts';
import type { WorkerAttributeDefinition } from './WorkerAttributeDefinition.ts';
import type { WorkerDraft } from './WorkerDraft.ts';

export const core = {
	bootStatus: (input: null, options?: CallOptions) =>
		call<BootStatus>('bootStatus', input, options),
	createData: (input: CreateData, options?: CallOptions) =>
		call<BootStatus>('createData', input, options),
	unlock: (input: Unlock, options?: CallOptions) => call<BootStatus>('unlock', input, options),
	changePassphrase: (input: ChangePassphrase, options?: CallOptions) =>
		call<SafetyCopyReceipt>('changePassphrase', input, options),
	restore: (input: Restore, options?: CallOptions) =>
		call<SafetyCopyReceipt>('restore', input, options),
	erase: (input: Erase, options?: CallOptions) => call<EraseReceipt>('erase', input, options),
	syncAccount: (input: null, options?: CallOptions) =>
		call<SyncAccount>('syncAccount', input, options),
	syncStatus: (input: null, options?: CallOptions) =>
		call<SyncStatus>('syncStatus', input, options),
	sync: (input: SyncCommand, options?: CallOptions) => call<SyncReply>('sync', input, options),
	listAgitations: (input: null, options?: CallOptions) =>
		call<Array<Agitation>>('listAgitations', input, options),
	addAgitation: (input: AddAgitation, options?: CallOptions) =>
		save<Agitation>('addAgitation', input, options),
	saveAgitations: (input: SaveAgitations, options?: CallOptions) =>
		save<Array<Agitation>>('saveAgitations', input, options),
	listLanguages: (input: null, options?: CallOptions) =>
		call<Array<Language>>('listLanguages', input, options),
	addLanguage: (input: AddLanguage, options?: CallOptions) =>
		save<Language>('addLanguage', input, options),
	saveLanguages: (input: SaveLanguages, options?: CallOptions) =>
		save<Array<Language>>('saveLanguages', input, options),
	readDraft: (input: ReadDraft, options?: CallOptions) =>
		call<WorkerDraft | null>('readDraft', input, options),
	saveDraft: (input: SaveDraft, options?: CallOptions) =>
		call<WorkerDraft>('saveDraft', input, options),
	deleteDraft: (input: DeleteDraft, options?: CallOptions) =>
		call<string>('deleteDraft', input, options),
	listViews: (input: null, options?: CallOptions) =>
		call<Array<SavedView>>('listViews', input, options),
	createView: (input: CreateView, options?: CallOptions) =>
		save<SavedView>('createView', input, options),
	changeView: (input: ChangeView, options?: CallOptions) =>
		save<SavedView>('changeView', input, options),
	deleteView: (input: DeleteView, options?: CallOptions) =>
		save<string>('deleteView', input, options),
	saveAttributes: (input: SaveAttributes, options?: CallOptions) =>
		save<Array<WorkerAttributeDefinition>>('saveAttributes', input, options),
	saveConfiguration: (input: SaveConfiguration, options?: CallOptions) =>
		save<Array<WorkerAttributeDefinition>>('saveConfiguration', input, options),
	previewConfiguration: (input: ConfigurationProposal, options?: CallOptions) =>
		call<ConfigurationPreview>('previewConfiguration', input, options),
	suggestAbbreviations: (input: ConfigurationProposal, options?: CallOptions) =>
		call<Array<ConfigurationPreviewAbbreviation>>('suggestAbbreviations', input, options),
	previewMerge: (input: PreviewMerge, options?: CallOptions) =>
		call<MergePreview>('previewMerge', input, options),
	mergeWorkers: (input: MergeWorkers, options?: CallOptions) =>
		save<MergeCommitted>('mergeWorkers', input, options)
};
