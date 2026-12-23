import { expect } from '../fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from '../map.ts';
import { sixGroupWorksite } from '../mapping-composition-dataset.ts';
import { addAttributes, addWorkers, worksiteScopedId } from '../worksite-builder.ts';
import type { Scenario } from './workers-filtered.ts';

let departmentId = 'scenario-department';

/**
 * The map grouped by Department: six groups of six, tied across groups, with some long,
 * repeated and accented names (e2e/mapping-composition-dataset.ts).
 */
export const scenario: Scenario = {
	get path() {
		return `/mapping?group=${departmentId}`;
	},

	async build(request) {
		departmentId = await worksiteScopedId(request, 'scenario-department');
		const { attributes, workers, relationships } = sixGroupWorksite();
		await addAttributes(
			request,
			attributes.map((attribute) => ({ ...attribute, id: departmentId, kind: 'category' }))
		);
		const ids: string[] = [];
		for (const [index, worker] of workers.entries()) {
			// A Relationship is stored from both ends, so naming the Workers already made is enough.
			const earlier = relationships.flatMap(([a, b]) =>
				Math.max(a, b) === index ? [ids[Math.min(a, b)]!] : []
			);
			const [id] = await addWorkers(request, [
				{
					name: worker.name,
					attributes: { [departmentId]: worker.attributes.Department! },
					relationships: earlier
				}
			]);
			ids.push(id!);
		}
	},

	async shows(page, timeout = 60_000) {
		await waitForMapInteraction(page, timeout);
		await waitForSceneReady(page, {}, timeout);
		await expect(page.locator('g[role="button"][data-node-id]')).toHaveCount(36, { timeout });
		await page.evaluate(() => document.fonts.ready.then(() => undefined));
	}
};
