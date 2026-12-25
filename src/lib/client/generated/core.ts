// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { BootStatus } from './BootStatus.ts';
import type { ChangePassphrase } from './ChangePassphrase.ts';
import type { CreateData } from './CreateData.ts';
import type { Erase } from './Erase.ts';
import type { EraseReceipt } from './EraseReceipt.ts';
import type { Language } from './Language.ts';
import type { Restore } from './Restore.ts';
import type { SafetyCopyReceipt } from './SafetyCopyReceipt.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SyncAccount } from './SyncAccount.ts';
import type { SyncCommand } from './SyncCommand.ts';
import type { SyncReply } from './SyncReply.ts';
import type { SyncStatus } from './SyncStatus.ts';
import type { Unlock } from './Unlock.ts';

export const core = {
	bootStatus: (input: null) => call<BootStatus>('bootStatus', input),
	createData: (input: CreateData) => call<BootStatus>('createData', input),
	unlock: (input: Unlock) => call<BootStatus>('unlock', input),
	changePassphrase: (input: ChangePassphrase) => call<SafetyCopyReceipt>('changePassphrase', input),
	restore: (input: Restore) => call<SafetyCopyReceipt>('restore', input),
	erase: (input: Erase) => call<EraseReceipt>('erase', input),
	syncAccount: (input: null) => call<SyncAccount>('syncAccount', input),
	syncStatus: (input: null) => call<SyncStatus>('syncStatus', input),
	sync: (input: SyncCommand) => call<SyncReply>('sync', input),
	listAgitations: (input: null) => call<Array<Agitation>>('listAgitations', input),
	addAgitation: (input: AddAgitation) => save<Agitation>('addAgitation', input),
	saveAgitations: (input: SaveAgitations) => save<Array<Agitation>>('saveAgitations', input),
	listLanguages: (input: null) => call<Array<Language>>('listLanguages', input),
	addLanguage: (input: AddLanguage) => save<Language>('addLanguage', input),
	saveLanguages: (input: SaveLanguages) => save<Array<Language>>('saveLanguages', input)
};
