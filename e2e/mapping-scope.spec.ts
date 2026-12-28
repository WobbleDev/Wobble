import { randomUUID } from 'node:crypto';
import { type APIRequestContext, type Page } from '@playwright/test';
import { expect, test } from './fixtures.ts';
import { waitForMapInteraction, waitForSceneReady } from './map.ts';
import { wireDefinitions, wireWorkerAttributes } from './answer-wire.ts';
import { call } from './calls.ts';

test.use({ reducedMotion: 'reduce' });

async function seed(request: APIRequestContext) {
	const teamId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{ id: teamId, name: 'Team', kind: 'category', options: ['Shipping', 'Support'] }
		])
	);
	expect(configured.ok()).toBeTruthy();
	const ids: string[] = [];
	for (const [name, assessment, team] of [
		['Worker 01', 'Leader', 'Shipping'],
		['Worker 02', 'Supporter', 'Shipping'],
		['Worker 03', 'Supporter', 'Support'],
		['Worker 04', 'Hostile', 'Support']
	] as const) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment,
			attributes: wireWorkerAttributes({ [teamId]: team }),
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
		ids.push((await created.json()).worker.id);
	}
	const related = await call(
		request,
		'saveWorker',
		{
			name: 'Worker 01',
			email: '',
			phone: '',
			assessment: 'Leader',
			attributes: wireWorkerAttributes({ [teamId]: 'Shipping' }),
			agitations: [],
			languages: [],
			relationships: [ids[1]],
			notes: []
		},
		{ id: ids[0] }
	);
	expect(related.ok()).toBeTruthy();
	return { ids, teamId };
}

type WorkerSnapshot = { x: string | null; y: string | null; ariaLabel: string | null };

async function readWorkerSnapshots(page: Page): Promise<Record<string, WorkerSnapshot>> {
	const buttons = page.locator('[data-testid="relationship-map-surface"] button[data-node-id]');
	const entries = await buttons.evaluateAll((nodes) =>
		nodes.map((node) => [
			node.getAttribute('data-node-id') ?? '',
			{
				x: node.getAttribute('data-world-x'),
				y: node.getAttribute('data-world-y'),
				ariaLabel: node.getAttribute('aria-label')
			}
		])
	);
	return Object.fromEntries(entries) as Record<string, WorkerSnapshot>;
}

function relationshipCountFromAria(ariaLabel: string | null): string | undefined {
	return ariaLabel?.match(/(\d+)\s+relationships?$/)?.[1];
}

async function seedChain(request: APIRequestContext) {
	const teamId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([{ id: teamId, name: 'Team', kind: 'category', options: ['Line'] }])
	);
	expect(configured.ok()).toBeTruthy();
	const names = ['Alpha', 'Bravo', 'Charlie', 'Delta'] as const;
	const attributes = wireWorkerAttributes({ [teamId]: 'Line' });
	const ids: string[] = [];
	for (const name of names) {
		const created = await call(request, 'createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes,
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
		expect(created.status()).toBe(201);
		ids.push((await created.json()).worker.id);
	}
	for (const [index, relationships] of [
		[0, [ids[1]]],
		[2, [ids[1], ids[3]]]
	] as [number, string[]][]) {
		const updated = await call(
			request,
			'saveWorker',
			{
				name: names[index],
				email: '',
				phone: '',
				assessment: 'Unassessed',
				attributes,
				agitations: [],
				languages: [],
				relationships,
				notes: []
			},
			{ id: ids[index] }
		);
		expect(updated.ok()).toBeTruthy();
	}
	return ids;
}

test('filters that leave nobody name the filters and clear only them', async ({
	page,
	request
}) => {
	await seed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	const reading = page.getByTestId('map-scope-reading');
	await expect(reading).toHaveText('4 of 4 workers');

	await page.getByRole('searchbox', { name: 'Find a worker' }).fill('Worker 0');
	for (const name of ['Leader', 'Supporter', 'Hostile']) {
		await page.getByRole('button', { name: new RegExp(`^${name}, \\d+ workers?, shown`) }).click();
	}
	await expect(page.getByTestId('map-empty-state')).toHaveAttribute('data-kind', 'filters');
	await expect(reading).toHaveText('0 of 4 workers · 4 hidden by filters');

	await page.getByTestId('map-empty-state').getByRole('button', { name: 'Clear filters' }).click();
	await expect(page.getByTestId('map-empty-state')).toHaveCount(0);
	await expect(reading).toHaveText('4 of 4 workers');
	// The search is its own scope: Clear filters leaves it.
	await expect(page.getByRole('searchbox', { name: 'Find a worker' })).toHaveValue('Worker 0');
});

test('Isolate states drawn, listed and isolated-away counts that match the Map table', async ({
	page,
	request
}) => {
	const { ids } = await seed(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	const reading = page.getByTestId('map-scope-reading');

	// Hide Hostile so drawn and total differ, then isolate Worker 01 (one Relationship).
	await page.getByRole('button', { name: /^Hostile, \d+ workers?, shown/ }).click();
	await page.locator(`[data-node-id="${ids[0]}"]`).click();
	await page.getByRole('button', { name: 'Isolate', exact: true }).click();

	await expect(reading).toHaveText('2 of 4 workers · 1 hidden by filters');
	const rows = page.getByTestId('mapping-table').getByRole('row');
	// One header row plus the listed Workers.
	await expect(rows).toHaveCount(1 + 2);
});

test('filtering leaves remaining worker world coordinates and relationship counts unchanged', async ({
	page,
	request
}) => {
	const { ids, teamId } = await seed(request);
	for (const path of ['/mapping', `/mapping?group=${teamId}`]) {
		await page.goto(path);
		await waitForMapInteraction(page);
		await waitForSceneReady(page);
		const surface = page.getByTestId('relationship-map-surface');
		await expect(surface.locator('button[data-node-id]')).toHaveCount(4);

		const baseline = await readWorkerSnapshots(page);

		// Hide Hostile (Worker 04) via the Assessment color key.
		const hostileKey = page
			.getByRole('group', { name: 'Assessment color key' })
			.getByRole('button', { name: /^Hostile,/ });
		await hostileKey.click();
		await expect(surface.locator(`button[data-node-id="${ids[3]}"]`)).toHaveCount(0);
		const afterAssessment = await readWorkerSnapshots(page);
		expect(Object.keys(afterAssessment).sort()).toEqual([ids[0], ids[1], ids[2]].sort());
		for (const id of [ids[0], ids[1], ids[2]]) {
			expect(afterAssessment[id].x).toBe(baseline[id].x);
			expect(afterAssessment[id].y).toBe(baseline[id].y);
			expect(relationshipCountFromAria(afterAssessment[id].ariaLabel)).toBe(
				relationshipCountFromAria(baseline[id].ariaLabel)
			);
		}

		// Also narrow contextually to Shipping (Worker 01 and Worker 02).
		await page.getByRole('button', { name: /^Filter/ }).click();
		await page
			.locator('#map-filter-panel')
			.getByTestId('map-include-filters')
			.getByRole('button', { name: 'Narrow to Team', exact: true })
			.click();
		await page.getByRole('menuitemcheckbox', { name: 'Shipping', exact: true }).click();
		await page.getByRole('button', { name: /^Filter/ }).click();
		await expect(surface.locator('button[data-node-id]')).toHaveCount(2);

		const afterContext = await readWorkerSnapshots(page);
		expect(Object.keys(afterContext).sort()).toEqual([ids[0], ids[1]].sort());
		for (const id of [ids[0], ids[1]]) {
			expect(afterContext[id].x).toBe(baseline[id].x);
			expect(afterContext[id].y).toBe(baseline[id].y);
			expect(relationshipCountFromAria(afterContext[id].ariaLabel)).toBe(
				relationshipCountFromAria(baseline[id].ariaLabel)
			);
		}

		// Clear filters and verify every hidden worker returns at its exact original coordinates.
		await page.getByRole('button', { name: /^Filter/ }).click();
		await page.getByRole('button', { name: 'Clear filters' }).click();
		await expect(surface.locator('button[data-node-id]')).toHaveCount(4);
		const restored = await readWorkerSnapshots(page);
		for (const id of ids) {
			expect(restored[id].x).toBe(baseline[id].x);
			expect(restored[id].y).toBe(baseline[id].y);
			expect(relationshipCountFromAria(restored[id].ariaLabel)).toBe(
				relationshipCountFromAria(baseline[id].ariaLabel)
			);
		}
	}
});

test('Isolate on A -> B -> C -> D ghosts C, hides D, draws 2 ties, and restores camera on exit', async ({
	page,
	request
}) => {
	const [aId, bId, cId, dId] = await seedChain(request);
	await page.goto('/mapping');
	await waitForMapInteraction(page);
	await waitForSceneReady(page);
	const surface = page.getByTestId('relationship-map-surface');

	const beforeCamera = {
		x: await surface.getAttribute('data-camera-x'),
		y: await surface.getAttribute('data-camera-y'),
		zoom: await surface.getAttribute('data-camera-zoom')
	};

	await surface.locator(`button[data-node-id="${aId}"]`).click();
	const isolate = page.getByRole('button', { name: 'Isolate', exact: true });
	await isolate.click();
	await waitForSceneReady(page);

	const btnA = surface.locator(`button[data-node-id="${aId}"]`);
	const btnB = surface.locator(`button[data-node-id="${bId}"]`);
	const btnC = surface.locator(`button[data-node-id="${cId}"]`);
	const btnD = surface.locator(`button[data-node-id="${dId}"]`);

	await expect(btnA).toBeAttached();
	await expect(btnB).toBeAttached();
	await expect(btnC).toBeAttached();
	await expect(btnD).toHaveCount(0);
	await expect(btnA).not.toHaveAttribute('data-ghosted', 'true');
	await expect(btnB).not.toHaveAttribute('data-ghosted', 'true');
	await expect(btnC).toHaveAttribute('data-ghosted', 'true');
	await expect(surface).toHaveAttribute('data-tie-count', '2');

	await isolate.click();
	await waitForSceneReady(page);
	await expect(btnD).toBeAttached();
	await expect(surface).toHaveAttribute('data-camera-x', beforeCamera.x ?? '');
	await expect(surface).toHaveAttribute('data-camera-y', beforeCamera.y ?? '');
	await expect(surface).toHaveAttribute('data-camera-zoom', beforeCamera.zoom ?? '');
});
