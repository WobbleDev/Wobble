import { expect, testId } from '../fixtures.ts';
import { appReady } from '../page-ready.ts';
import { answerRow } from '../configuration-outline.ts';
import type { CoreScenario } from '../owned-shim.ts';

/** The Attribute whose answers nest five levels deep, and that branch from the top down. */
export const attributeName = 'Location';
export const branch = [
	'North Region',
	'Harbor Campus',
	'Building Two',
	'Ground Floor',
	'Loading Dock'
];

/**
 * Configuration with a deep answer hierarchy: the five-level branch above, held by one Worker
 * at its deepest answer, and beside it a repeated label that only its path tells apart.
 */
export const scenario: CoreScenario = {
	path: '/configuration',
	shimEnv: {},

	async build(request) {
		// Ids are unique across Worksites, and the specs' shim holds many.
		const attribute = testId('location');
		const id = (key: string) => `${attribute}~${key}`;
		const configured = await request.put('/api/attributes', {
			data: [
				{
					id: attribute,
					name: attributeName,
					kind: 'tag',
					options: [
						...branch.map((value, level) => ({
							id: id(`level-${level}`),
							value,
							...(level > 0 ? { parentId: id(`level-${level - 1}`) } : {})
						})),
						{ id: id('hill'), value: 'Hill Campus', parentId: id('level-0') },
						{ id: id('hill-night'), value: 'Night Desk', parentId: id('hill') },
						{ id: id('south'), value: 'South Region' },
						{ id: id('south-night'), value: 'Night Desk', parentId: id('south') }
					]
				}
			]
		});
		expect(configured.ok(), await configured.text()).toBeTruthy();
		// The branch has one holder, so each of its levels counts one Worker.
		for (const [name, answer] of [
			['Deep Holder', `level-${branch.length - 1}`],
			['Night Holder', 'south-night']
		] as const) {
			const created = await request.post('/api/workers', {
				data: {
					name,
					email: '',
					phone: '',
					assessment: 'Unassessed',
					attributes: { [attribute]: [id(answer)] },
					agitations: [],
					languages: [],
					relationships: [],
					notes: []
				}
			});
			expect(created.status(), await created.text()).toBe(201);
		}
	},

	async shows(page, timeout = 60_000) {
		// The deepest answer's row, so every level above it is there too.
		await expect(answerRow(page, branch.at(-1)!)).toBeVisible({ timeout });
		await appReady(page);
	}
};
