import type { APIRequestContext, Page } from '@playwright/test';
import { answerId } from '../answer-wire.ts';
import { expect } from '../fixtures.ts';
import { appReady } from '../page-ready.ts';
import {
	addAttributes,
	addLanguages,
	addWorkers,
	worksiteScopedId,
	type AttributeSeed
} from '../worksite-builder.ts';

/** A named screen with its data, for `npm run preview:scenario` and the browser specs. */
export interface Scenario {
	/** The screen to open. */
	path: string;
	/** Seeds an empty Worksite. */
	build(request: APIRequestContext): Promise<void>;
	/** Resolves once the screen shows what it should; throws if it does not in time. */
	shows(page: Page, timeout?: number): Promise<void>;
}

/** The Worksite's vocabulary, in the order the Workers table and the filter bar read it. */
export const attributeDefs = [
	{
		id: 'scenario-department',
		name: 'Department',
		kind: 'category',
		options: ['Front of House', 'Back of House']
	},
	{ id: 'scenario-role', name: 'Role', kind: 'category', options: ['Server', 'Cook'] },
	{ id: 'scenario-shifts', name: 'Shifts', kind: 'tag', options: ['Dinner', 'Brunch'] }
] satisfies AttributeSeed[];

const [department, role, shifts] = attributeDefs;

/** The Workers table filtered to Servers: Ada and Katherine show, Grace (a Cook) does not. */
export const scenario: Scenario = {
	get path() {
		return `/workers?f=${role.id}:${encodeURIComponent(answerId(role.id, 'Server'))}`;
	},

	async build(request) {
		for (const definition of attributeDefs) {
			const name = `scenario-${definition.name.toLowerCase()}`;
			definition.id = await worksiteScopedId(request, name);
		}
		await addAttributes(request, attributeDefs);
		const languages = await addLanguages(request, ['Polish', 'Spanish']);
		const names = ['Ada Lovelace', 'Grace Hopper', 'Katherine Johnson'];
		await addWorkers(
			request,
			names.map((name, index) => ({
				name,
				assessment: 'Supporter',
				attributes: {
					[department.id]: department.options[0],
					[role.id]: role.options[index % 2],
					[shifts.id]: [shifts.options[0]]
				},
				// Grace alone speaks both.
				languages: languages.slice(0, (index % 2) + 1)
			}))
		);
	},

	async shows(page, timeout = 60_000) {
		// These two rows and no others.
		await expect(page.locator('tbody tr[data-worker-id]')).toHaveText(
			[/Ada Lovelace/, /Katherine Johnson/],
			{ timeout }
		);
		await appReady(page);
	}
};
