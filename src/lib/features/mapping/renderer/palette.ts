import type { Assessment } from '../solver/types.ts';
import type { ThemeMode } from './types.ts';

const DEFAULT_LIGHT: Record<Assessment, string> = {
	leader: '#159A57',
	activist: '#2A6BE4',
	supporter: '#A44BC9',
	disengaged: '#C86E08',
	hostile: '#DC2E43',
	unassessed: '#828894'
};

const DEFAULT_DARK: Record<Assessment, string> = {
	leader: '#22C06E',
	activist: '#4B89FF',
	supporter: '#C06CE6',
	disengaged: '#E48B22',
	hostile: '#F14B5F',
	unassessed: '#8E95A3'
};

export function getAssessmentColor(assessment: Assessment, theme: ThemeMode): string {
	return theme === 'dark' ? DEFAULT_DARK[assessment] : DEFAULT_LIGHT[assessment];
}

export interface CanvasThemeTokens {
	paper: string;
	inset: string;
	chip: string;
	rule: string;
	communityFill: string;
	communityStroke: string;
	ink: string;
	ink2: string;
	ink3: string;
	ink4: string;
	grainColor: string;
	unassessedOutline: string;
	tie: string;
	tieBridge: string;
}

export function getCanvasTokens(theme: ThemeMode): CanvasThemeTokens {
	const fallback: CanvasThemeTokens =
		theme === 'dark'
			? {
					paper: '#202020',
					inset: '#343434',
					chip: '#414141',
					rule: 'rgba(255, 255, 255, 0.11)',
					communityFill: 'rgba(255, 255, 255, 0.025)',
					communityStroke: 'rgba(255, 255, 255, 0.09)',
					ink: '#F1F1F1',
					ink2: '#D6D6D6',
					ink3: '#B9B9B9',
					ink4: '#868686',
					grainColor: 'rgba(255, 255, 255, 0.011)',
					unassessedOutline: 'rgba(255,255,255,0.22)',
					tie: '#E0E0E0',
					tieBridge: 'rgba(224, 224, 224, 0.45)'
				}
			: {
					paper: '#FFFFFF',
					inset: '#F3F3F3',
					chip: '#EFEFEF',
					rule: 'rgba(25, 25, 25, 0.11)',
					communityFill: 'rgba(25, 25, 25, 0.022)',
					communityStroke: 'rgba(25, 25, 25, 0.10)',
					ink: '#191919',
					ink2: '#393939',
					ink3: '#585858',
					ink4: '#868686',
					grainColor: 'rgba(25, 25, 25, 0.018)',
					unassessedOutline: 'rgba(25,25,25,0.16)',
					tie: '#191919',
					tieBridge: 'rgba(25, 25, 25, 0.46)'
				};
	if (typeof document === 'undefined' || typeof getComputedStyle === 'undefined') {
		return fallback;
	}
	const computed = getComputedStyle(document.documentElement);
	const read = (name: string, fb: string) => computed.getPropertyValue(name).trim() || fb;
	return {
		...fallback,
		paper: read('--panel', fallback.paper),
		inset: read('--inset', fallback.inset),
		chip: read('--chip', fallback.chip),
		ink: read('--ink', fallback.ink),
		ink2: read('--ink-2', fallback.ink2),
		ink3: read('--ink-3', fallback.ink3),
		ink4: read('--rule-strong', fallback.ink4)
	};
}
