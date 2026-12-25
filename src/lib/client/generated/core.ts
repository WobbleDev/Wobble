// Generated from the list in crates/wobble-core/src/actions.rs. Do not edit.
import { call, save } from '../call.ts';
import type { AddAgitation } from './AddAgitation.ts';
import type { AddLanguage } from './AddLanguage.ts';
import type { Agitation } from './Agitation.ts';
import type { AppSettings } from './AppSettings.ts';
import type { AutoBackupRun } from './AutoBackupRun.ts';
import type { AutoBackupStatus } from './AutoBackupStatus.ts';
import type { BackUp } from './BackUp.ts';
import type { ChangeAutoBackup } from './ChangeAutoBackup.ts';
import type { DataFileInfo } from './DataFileInfo.ts';
import type { Language } from './Language.ts';
import type { ReadLogs } from './ReadLogs.ts';
import type { RecentLogs } from './RecentLogs.ts';
import type { RunAutoBackup } from './RunAutoBackup.ts';
import type { SaveAgitations } from './SaveAgitations.ts';
import type { SaveLanguages } from './SaveLanguages.ts';
import type { SaveSettings } from './SaveSettings.ts';

export const core = {
	listAgitations: (input: null) => call<Array<Agitation>>('listAgitations', input),
	addAgitation: (input: AddAgitation) => save<Agitation>('addAgitation', input),
	saveAgitations: (input: SaveAgitations) => save<Array<Agitation>>('saveAgitations', input),
	listLanguages: (input: null) => call<Array<Language>>('listLanguages', input),
	addLanguage: (input: AddLanguage) => save<Language>('addLanguage', input),
	saveLanguages: (input: SaveLanguages) => save<Array<Language>>('saveLanguages', input),
	readSettings: (input: null) => call<AppSettings>('readSettings', input),
	saveSettings: (input: SaveSettings) => call<AppSettings>('saveSettings', input),
	resetSettings: (input: null) => call<AppSettings>('resetSettings', input),
	backUp: (input: BackUp) => call<null>('backUp', input),
	readAutoBackup: (input: null) => call<AutoBackupStatus>('readAutoBackup', input),
	changeAutoBackup: (input: ChangeAutoBackup) => call<AutoBackupStatus>('changeAutoBackup', input),
	runAutoBackup: (input: RunAutoBackup | null) => call<AutoBackupRun>('runAutoBackup', input),
	readDataFile: (input: null) => call<DataFileInfo>('readDataFile', input),
	readLogs: (input: ReadLogs | null) => call<RecentLogs>('readLogs', input)
};
