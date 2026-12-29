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
	if (theme === 'dark') {
		return {
			paper: '#1C1D1F',
			inset: '#24262A',
			chip: '#2B2E33',
			rule: 'rgba(255, 255, 255, 0.11)',
			communityFill: 'rgba(255, 255, 255, 0.025)',
			communityStroke: 'rgba(255, 255, 255, 0.09)',
			ink: '#F2F3F5',
			ink2: '#B4BAC5',
			ink3: '#8A919E',
			ink4: '#5D6472',
			grainColor: 'rgba(255, 255, 255, 0.011)',
			unassessedOutline: 'rgba(255,255,255,0.22)',
			tie: '#CDD3DE',
			tieBridge: 'rgba(205, 211, 222, 0.45)'
		};
	}
	return {
		paper: '#FFFFFF',
		inset: '#F8F9FA',
		chip: '#EEF0F3',
		rule: 'rgba(17, 24, 39, 0.11)',
		communityFill: 'rgba(17, 24, 39, 0.022)',
		communityStroke: 'rgba(17, 24, 39, 0.10)',
		ink: '#14161A',
		ink2: '#4B5260',
		ink3: '#6C7382',
		ink4: '#9AA1AE',
		grainColor: 'rgba(17, 24, 39, 0.018)',
		unassessedOutline: 'rgba(20,22,26,0.16)',
		tie: '#3E4452',
		tieBridge: 'rgba(62, 68, 82, 0.46)'
	};
}
