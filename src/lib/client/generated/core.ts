// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save, type CallOptions } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { AppSettings } from './AppSettings.ts';
import type { AutoBackupRun } from './AutoBackupRun.ts';
import type { AutoBackupStatus } from './AutoBackupStatus.ts';
import type { BackUp } from './BackUp.ts';
import type { BootStatus } from './BootStatus.ts';
import type { ChangeAutoBackup } from './ChangeAutoBackup.ts';
import type { ChangePassphrase } from './ChangePassphrase.ts';
import type { ChangeView } from './ChangeView.ts';
import type { ChangeWorkers } from './ChangeWorkers.ts';
import type { ChangeWorksite } from './ChangeWorksite.ts';
import type { ChooseWorksite } from './ChooseWorksite.ts';
import type { ConfigurationPreview } from './ConfigurationPreview.ts';
import type { ConfigurationPreviewAbbreviation } from './ConfigurationPreviewAbbreviation.ts';
import type { ConfigurationProposal } from './ConfigurationProposal.ts';
import type { CreateData } from './CreateData.ts';
import type { CreateView } from './CreateView.ts';
import type { CreateWorker } from './CreateWorker.ts';
import type { CreateWorksite } from './CreateWorksite.ts';
import type { DataFileInfo } from './DataFileInfo.ts';
import type { DatasetReply } from './DatasetReply.ts';
import type { DeleteDraft } from './DeleteDraft.ts';
import type { DeleteView } from './DeleteView.ts';
import type { DeleteWorker } from './DeleteWorker.ts';
import type { EditWorker } from './EditWorker.ts';
import type { Erase } from './Erase.ts';
import type { EraseReceipt } from './EraseReceipt.ts';
import type { ImportReply } from './ImportReply.ts';
import type { ImportWorkers } from './ImportWorkers.ts';
import type { Language } from './Language.ts';
import type { MergeCommitted } from './MergeCommitted.ts';
import type { MergePreview } from './MergePreview.ts';
import type { MergeWorkers } from './MergeWorkers.ts';
import type { PreviewMerge } from './PreviewMerge.ts';
import type { ReadDraft } from './ReadDraft.ts';
import type { RecentLogs } from './RecentLogs.ts';
import type { Restore } from './Restore.ts';
import type { RunAutoBackup } from './RunAutoBackup.ts';
import type { RuntimeReply } from './RuntimeReply.ts';
import type { SafetyCopyReceipt } from './SafetyCopyReceipt.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveAttributes } from './SaveAttributes.ts';
import type { SaveConfiguration } from './SaveConfiguration.ts';
import type { SaveDraft } from './SaveDraft.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SaveSettings } from './SaveSettings.ts';
import type { SaveWorker } from './SaveWorker.ts';
import type { SavedView } from './SavedView.ts';
import type { SyncAccount } from './SyncAccount.ts';
import type { SyncCommand } from './SyncCommand.ts';
import type { SyncReply } from './SyncReply.ts';
import type { SyncStatus } from './SyncStatus.ts';
import type { Undo } from './Undo.ts';
import type { Undone } from './Undone.ts';
import type { Unlock } from './Unlock.ts';
import type { UnlockApp } from './UnlockApp.ts';
import type { Worker } from './Worker.ts';
import type { WorkerAttributeDefinition } from './WorkerAttributeDefinition.ts';
import type { WorkerDraft } from './WorkerDraft.ts';
import type { Worksite } from './Worksite.ts';
import type { WorksiteCount } from './WorksiteCount.ts';

export const core = {
	bootStatus: (input: null, options?: CallOptions) =>
		call<BootStatus>('bootStatus', input, options),
	readLogs: (input: null, options?: CallOptions) => call<RecentLogs>('readLogs', input, options),
	createData: (input: CreateData, options?: CallOptions) =>
		call<BootStatus>('createData', input, options),
	unlock: (input: Unlock, options?: CallOptions) => call<BootStatus>('unlock', input, options),
	lock: (input: null, options?: CallOptions) => call<BootStatus>('lock', input, options),
	unlockApp: (input: UnlockApp, options?: CallOptions) =>
		call<BootStatus>('unlockApp', input, options),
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
	loadDataset: (input: null, options?: CallOptions) =>
		call<DatasetReply>('loadDataset', input, options),
	countWorkers: (input: null, options?: CallOptions) =>
		call<Array<WorksiteCount>>('countWorkers', input, options),
	createWorksite: (input: CreateWorksite | null, options?: CallOptions) =>
		call<Worksite>('createWorksite', input, options),
	chooseWorksite: (input: ChooseWorksite, options?: CallOptions) =>
		call<Worksite>('chooseWorksite', input, options),
	changeWorksite: (input: ChangeWorksite, options?: CallOptions) =>
		save<Worksite>('changeWorksite', input, options),
	deleteWorksite: (input: null, options?: CallOptions) =>
		call<Worksite | null>('deleteWorksite', input, options),
	readRuntime: (input: null, options?: CallOptions) =>
		call<RuntimeReply>('readRuntime', input, options),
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
	createWorker: (input: CreateWorker, options?: CallOptions) =>
		save<Worker>('createWorker', input, options),
	importWorkers: (input: ImportWorkers, options?: CallOptions) =>
		save<ImportReply>('importWorkers', input, options),
	saveWorker: (input: SaveWorker, options?: CallOptions) =>
		save<Worker>('saveWorker', input, options),
	editWorker: (input: EditWorker, options?: CallOptions) =>
		save<Worker>('editWorker', input, options),
	changeWorkers: (input: ChangeWorkers, options?: CallOptions) =>
		save<null>('changeWorkers', input, options),
	deleteWorker: (input: DeleteWorker, options?: CallOptions) =>
		save<string>('deleteWorker', input, options),
	undo: (input: Undo, options?: CallOptions) => call<Undone>('undo', input, options),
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
		save<MergeCommitted>('mergeWorkers', input, options),
	readSettings: (input: null, options?: CallOptions) =>
		call<AppSettings>('readSettings', input, options),
	saveSettings: (input: SaveSettings, options?: CallOptions) =>
		call<AppSettings>('saveSettings', input, options),
	resetSettings: (input: null, options?: CallOptions) =>
		call<AppSettings>('resetSettings', input, options),
	backUp: (input: BackUp, options?: CallOptions) => call<null>('backUp', input, options),
	readAutoBackup: (input: null, options?: CallOptions) =>
		call<AutoBackupStatus>('readAutoBackup', input, options),
	changeAutoBackup: (input: ChangeAutoBackup, options?: CallOptions) =>
		call<AutoBackupStatus>('changeAutoBackup', input, options),
	runAutoBackup: (input: RunAutoBackup, options?: CallOptions) =>
		call<AutoBackupRun>('runAutoBackup', input, options),
	readDataFile: (input: null, options?: CallOptions) =>
		call<DataFileInfo>('readDataFile', input, options)
};
