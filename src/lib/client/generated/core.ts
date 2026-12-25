// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save, type CallOptions } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { ChangeView } from './ChangeView.ts';
import type { CreateView } from './CreateView.ts';
import type { DeleteDraft } from './DeleteDraft.ts';
import type { DeleteView } from './DeleteView.ts';
import type { Language } from './Language.ts';
import type { ReadDraft } from './ReadDraft.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveDraft } from './SaveDraft.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SavedView } from './SavedView.ts';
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
		save<string>('deleteView', input, options)
};
