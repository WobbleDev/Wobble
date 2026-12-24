// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { Language } from './Language.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveLanguages } from './SaveLanguages.ts';

export const core = {
	listAgitations: (input: null) => call<Array<Agitation>>('listAgitations', input),
	addAgitation: (input: AddAgitation) => call<Agitation>('addAgitation', input),
	saveAgitations: (input: SaveAgitations) => call<Array<Agitation>>('saveAgitations', input),
	listLanguages: (input: null) => call<Array<Language>>('listLanguages', input),
	addLanguage: (input: AddLanguage) => call<Language>('addLanguage', input),
	saveLanguages: (input: SaveLanguages) => call<Array<Language>>('saveLanguages', input)
};
