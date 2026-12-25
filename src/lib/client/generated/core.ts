// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { ChangeWorkers } from './ChangeWorkers.ts';
import type { CreateWorker } from './CreateWorker.ts';
import type { DeleteWorker } from './DeleteWorker.ts';
import type { EditWorker } from './EditWorker.ts';
import type { ImportReply } from './ImportReply.ts';
import type { ImportWorkers } from './ImportWorkers.ts';
import type { Language } from './Language.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SaveWorker } from './SaveWorker.ts';
import type { Undo } from './Undo.ts';
import type { Undone } from './Undone.ts';
import type { Worker } from './Worker.ts';

export const core = {
	listAgitations: (input: null) => call<Array<Agitation>>('listAgitations', input),
	addAgitation: (input: AddAgitation) => save<Agitation>('addAgitation', input),
	saveAgitations: (input: SaveAgitations) => save<Array<Agitation>>('saveAgitations', input),
	listLanguages: (input: null) => call<Array<Language>>('listLanguages', input),
	addLanguage: (input: AddLanguage) => save<Language>('addLanguage', input),
	saveLanguages: (input: SaveLanguages) => save<Array<Language>>('saveLanguages', input),
	createWorker: (input: CreateWorker) => save<Worker>('createWorker', input),
	importWorkers: (input: ImportWorkers) => save<ImportReply>('importWorkers', input),
	saveWorker: (input: SaveWorker) => save<Worker>('saveWorker', input),
	editWorker: (input: EditWorker) => save<Worker>('editWorker', input),
	changeWorkers: (input: ChangeWorkers) => save<null>('changeWorkers', input),
	deleteWorker: (input: DeleteWorker) => save<string>('deleteWorker', input),
	undo: (input: Undo) => call<Undone>('undo', input)
};
