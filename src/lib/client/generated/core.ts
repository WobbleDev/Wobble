// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save, type CallOptions } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { ChangeWorksite } from './ChangeWorksite.ts';
import type { ChooseWorksite } from './ChooseWorksite.ts';
import type { CreateWorksite } from './CreateWorksite.ts';
import type { DatasetReply } from './DatasetReply.ts';
import type { Language } from './Language.ts';
import type { RuntimeReply } from './RuntimeReply.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { Worksite } from './Worksite.ts';
import type { WorksiteCount } from './WorksiteCount.ts';

export const core = {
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
		save<Array<Language>>('saveLanguages', input, options)
};
