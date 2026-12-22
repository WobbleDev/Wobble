import type {
	Agitation,
	Language,
	Worker,
	WorkerAttributeDefinition,
	Worksite
} from '#lib/domain-vocabulary.ts';
import type { AppSettings } from './app-settings.ts';

export type WorksiteDataset = {
	workers: Worker[];
	attributes: WorkerAttributeDefinition[];
	agitations: Agitation[];
	languages: Language[];
	worksite: Worksite | null;
	worksites: Worksite[];
	settings: AppSettings;
};
