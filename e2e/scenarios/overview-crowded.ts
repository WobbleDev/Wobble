import { expect } from '../fixtures.ts';
import { appReady } from '../page-ready.ts';
import { addAgitations, addAttributes, addWorkers, worksiteScopedId } from '../worksite-builder.ts';
import type { Scenario } from './workers-filtered.ts';

/**
 * Overview with more than it can show at once on a small window: twelve Departments with one
 * Worker each and twelve Agitations, so the matrix scrolls and the breakdown pages.
 */
export const scenario: Scenario = {
	path: '/overview',

	async build(request) {
		const teams = Array.from({ length: 12 }, (_, i) => `Team ${String(i + 1).padStart(2, '0')}`);
		const [department] = await addAttributes(request, [
			{
				id: await worksiteScopedId(request, 'scenario-department'),
				name: 'Department',
				kind: 'category',
				options: teams
			}
		]);
		const causes = await addAgitations(
			request,
			teams.map((_, i) => `Cause ${i + 1}`)
		);
		await addWorkers(
			request,
			teams.map((team, i) => ({
				name: `Worker ${i + 1}`,
				assessment: i % 3 === 0 ? 'Leader' : 'Supporter',
				attributes: { [department]: team },
				agitations: [causes[i]!, causes[(i + 1) % causes.length]!]
			}))
		);
	},

	async shows(page, timeout = 60_000) {
		// The matrix has fitted its rows. Their names are data, so they read the same in any language.
		await expect(
			page.locator('[data-agitations-ready="true"] tbody th[title^="Cause "]').first()
		).toBeVisible({ timeout });
		await appReady(page);
	}
};
