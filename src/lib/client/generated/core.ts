// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save, type CallOptions } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { ChangeView } from './ChangeView.ts';
import type { ChangeWorkers } from './ChangeWorkers.ts';
import type { CreateView } from './CreateView.ts';
import type { CreateWorker } from './CreateWorker.ts';
import type { DeleteDraft } from './DeleteDraft.ts';
import type { DeleteView } from './DeleteView.ts';
import type { DeleteWorker } from './DeleteWorker.ts';
import type { EditWorker } from './EditWorker.ts';
import type { ImportReply } from './ImportReply.ts';
import type { ImportWorkers } from './ImportWorkers.ts';
import type { Language } from './Language.ts';
import type { ReadDraft } from './ReadDraft.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveDraft } from './SaveDraft.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SaveWorker } from './SaveWorker.ts';
import type { SavedView } from './SavedView.ts';
import type { Undo } from './Undo.ts';
import type { Undone } from './Undone.ts';
import type { Worker } from './Worker.ts';
import type { WorkerDraft } from './WorkerDraft.ts';

export const core = {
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
	undo: (input: Undo, options?: CallOptions) => call<Undone>('undo', input, options)
};
