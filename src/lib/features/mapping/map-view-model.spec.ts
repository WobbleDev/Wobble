// @module-tag mapping
import { describe, expect, it } from 'vitest';
import type { WorkerGraphLink, WorkerGraphNode } from './engine/graph.ts';
import {
	deriveVisibleGraph,
	dossierNeighbours,
	isIsolateInEffect,
	isolateDrawnLinkIds,
	isolateNeighbourhood,
	cameraForSize,
	referenceFromCamera,
	viewportFactor,
	labelledWorkerIds,
	linkRegions,
	resolveEffectiveLayout
} from './map-view-model.ts';
import { answerIdsFixture, attributeFixture } from '#lib/testing/mapping/answer-fixtures.ts';

const department = attributeFixture({
	id: 'dept',
	name: 'Department',
	kind: 'category',
	options: ['Front of House', 'Back of House']
});

function node(id: string, relationshipCount = 0, departmentValue = ''): WorkerGraphNode {
	return {
		id,
		name: id,
		assessment: 'Unassessed',
		attributes: answerIdsFixture({ dept: departmentValue }),
		relationshipCount
	};
}

function link(source: string, target: string): WorkerGraphLink {
	return { id: JSON.stringify([source, target]), source, target, value: 1 };
}

describe('resolveEffectiveLayout', () => {
	it.each([
		{
			name: 'Grouped stays Grouped when grouped',
			layout: 'grouped',
			grouped: true,
			expected: 'grouped'
		},
		{ name: 'Free stays Free when grouped', layout: 'free', grouped: true, expected: 'free' },
		{
			name: 'A stored Grouped choice draws ungrouped with no grouping',
			layout: 'grouped',
			grouped: false,
			expected: 'free'
		},
		{
			name: 'A stored free choice draws ungrouped with no grouping',
			layout: 'free',
			grouped: false,
			expected: 'free'
		}
	] as const)('$name', ({ layout, grouped, expected }) => {
		expect(resolveEffectiveLayout(layout, grouped ? department : undefined)).toBe(expected);
	});
});

describe('isIsolateInEffect', () => {
	it('needs both the focus and a selected Worker', () => {
		expect(isIsolateInEffect(true, 'a')).toBe(true);
		expect(isIsolateInEffect(true, '')).toBe(false);
		expect(isIsolateInEffect(false, 'a')).toBe(false);
	});
});

describe('deriveVisibleGraph', () => {
	const nodes = [node('a'), node('b'), node('c')];
	const links = [link('a', 'b'), link('b', 'c'), link('a', 'c')];

	it('keeps every node and link when nothing is excluded', () => {
		const visible = deriveVisibleGraph(nodes, links, new Set());

		expect(visible.nodes.map((entry) => entry.id)).toEqual(['a', 'b', 'c']);
		expect(visible.links.map((entry) => entry.id)).toEqual(links.map((entry) => entry.id));
	});

	it('removes an excluded node and every link that touched it', () => {
		const visible = deriveVisibleGraph(nodes, links, new Set(['b']));

		expect(visible.nodes.map((entry) => entry.id)).toEqual(['a', 'c']);
		expect(visible.links.map((entry) => entry.id)).toEqual([link('a', 'c').id]);
	});

	it('returns nothing when every node is excluded', () => {
		const visible = deriveVisibleGraph(nodes, links, new Set(['a', 'b', 'c']));

		expect(visible.nodes).toEqual([]);
		expect(visible.links).toEqual([]);
	});
});

describe('labelledWorkerIds', () => {
	it('names the small filtered population, keeping a bounded priority set for dense drawings', () => {
		const crew = Array.from({ length: 30 }, (_, i) => node(String(i), i));
		expect(labelledWorkerIds(crew.slice(0, 8)).size).toBe(8);
		expect([...labelledWorkerIds(crew)]).toEqual(['29', '28', '27', '26', '25']);
	});
	it('keeps the selected and hovered workers and fills the rest by Relationship count', () => {
		const ids = labelledWorkerIds([node('a', 1), node('b', 9), node('c', 5), node('d', 7)], {
			selectedId: 'a',
			hoveredId: 'c',
			cap: 3
		});

		expect([...ids].sort()).toEqual(['a', 'b', 'c']);
	});

	it('keeps a selection even when it would exceed the cap', () => {
		const ids = labelledWorkerIds([node('a', 1), node('b', 9)], {
			selectedId: 'a',
			hoveredId: 'b',
			cap: 1
		});

		expect([...ids].sort()).toEqual(['a', 'b']);
	});

	it('labels the highest-relationship workers when nothing is selected', () => {
		const ids = labelledWorkerIds([node('a', 1), node('b', 9), node('c', 5)], { cap: 2 });

		expect([...ids].sort()).toEqual(['b', 'c']);
	});
});

describe('linkRegions', () => {
	it('reads a link between two workers in one region as within', () => {
		const readings = linkRegions(
			[node('a', 0, 'Front'), node('b', 0, 'Front')],
			[link('a', 'b')],
			department
		);

		expect(readings.get(link('a', 'b').id)).toBe('within');
	});

	it('reads a link between two regions as cross', () => {
		const readings = linkRegions(
			[node('a', 0, 'Front'), node('b', 0, 'Back')],
			[link('a', 'b')],
			department
		);

		expect(readings.get(link('a', 'b').id)).toBe('cross');
	});

	it('reads every link as within without a grouping', () => {
		const readings = linkRegions(
			[node('a', 0, 'Front'), node('b', 0, 'Back')],
			[link('a', 'b')],
			undefined
		);

		expect(readings.size).toBe(0);
	});
});

describe('isolateNeighbourhood', () => {
	// a - b - c - d, plus a lone worker e.
	const nodes = ['a', 'b', 'c', 'd', 'e'].map((id) => node(id));
	const links = [link('a', 'b'), link('b', 'c'), link('c', 'd')];
	const adjacency = new Map<string, Set<string>>([
		['a', new Set(['b'])],
		['b', new Set(['a', 'c'])],
		['c', new Set(['b', 'd'])],
		['d', new Set(['c'])],
		['e', new Set()]
	]);

	it('keeps the selected worker, the first degree and the second, ghosting only the second', () => {
		const result = isolateNeighbourhood(adjacency, 'a', true);

		expect([...(result?.keptIds ?? [])].sort()).toEqual(['a', 'b', 'c']);
		expect([...(result?.firstDegree ?? [])]).toEqual(['b']);
		expect([...(result?.secondDegree ?? [])]).toEqual(['c']);
		expect(result?.secondDegree.has('a')).toBe(false);
		expect(result?.secondDegree.has('b')).toBe(false);
		expect(result?.keptIds.has('d')).toBe(false);
	});

	it('drops the links of the workers outside the neighbourhood', () => {
		const kept = isolateNeighbourhood(adjacency, 'a', true)?.keptIds ?? new Set<string>();
		const outside = new Set(nodes.filter((entry) => !kept.has(entry.id)).map((n) => n.id));
		const visible = deriveVisibleGraph(nodes, links, outside);

		expect(visible.nodes.map((entry) => entry.id)).toEqual(['a', 'b', 'c']);
		expect(visible.links.map((entry) => entry.id)).toEqual([link('a', 'b').id, link('b', 'c').id]);
	});

	it('keeps a worker with no Relationships to themselves', () => {
		const result = isolateNeighbourhood(adjacency, 'e', true);

		expect([...(result?.keptIds ?? [])]).toEqual(['e']);
		expect(result?.firstDegree.size).toBe(0);
		expect(result?.secondDegree.size).toBe(0);
	});

	it('is undefined when not isolated or nothing is selected', () => {
		expect(isolateNeighbourhood(adjacency, 'a', false)).toBeUndefined();
		expect(isolateNeighbourhood(adjacency, '', true)).toBeUndefined();
	});
});

describe('isolateDrawnLinkIds', () => {
	// a—b—c—d is a chain; a—f—b closes a triangle off it, and d—e leaves the neighbourhood.
	const links = [
		link('a', 'b'),
		link('a', 'f'),
		link('b', 'f'),
		link('b', 'c'),
		link('b', 'd'),
		link('c', 'd'),
		link('d', 'e')
	];
	const adjacency = new Map<string, Set<string>>([
		['a', new Set(['b', 'f'])],
		['b', new Set(['a', 'c', 'd', 'f'])],
		['c', new Set(['b', 'd'])],
		['d', new Set(['b', 'c', 'e'])],
		['e', new Set(['d'])],
		['f', new Set(['a', 'b'])]
	]);
	const neighbourhood = isolateNeighbourhood(adjacency, 'a', true)!;

	it('draws the ties touching the selected worker and the first↔first ones', () => {
		const drawn = isolateDrawnLinkIds(links, neighbourhood);

		expect(drawn.has(link('a', 'b').id)).toBe(true);
		expect(drawn.has(link('a', 'f').id)).toBe(true);
		expect(drawn.has(link('b', 'f').id)).toBe(true);
	});

	it('draws the faded tie from a first- to a second-degree worker', () => {
		const drawn = isolateDrawnLinkIds(links, neighbourhood);

		expect([...neighbourhood.secondDegree].sort()).toEqual(['c', 'd']);
		expect(drawn.has(link('b', 'c').id)).toBe(true);
		expect(drawn.has(link('b', 'd').id)).toBe(true);
	});

	it('leaves two second-degree workers, and anyone outside the neighbourhood, unwired', () => {
		const drawn = isolateDrawnLinkIds(links, neighbourhood);

		expect(drawn.has(link('c', 'd').id)).toBe(false);
		expect(drawn.has(link('d', 'e').id)).toBe(false);
		expect(drawn.size).toBe(5);
	});
});

describe('dossierNeighbours', () => {
	it('sorts names alphabetically and carries each relationship count', () => {
		const nodes = [
			{ ...node('cy', 4), name: 'Cy' },
			{ ...node('ana', 2), name: 'Ana' },
			{ ...node('bo', 1), name: 'Bo' }
		];
		const neighbours = dossierNeighbours(
			'selected',
			new Map([['selected', new Set(['cy', 'ana', 'bo'])]]),
			new Map(nodes.map((worker) => [worker.id, worker]))
		);
		expect(neighbours.map(({ name, relationshipCount }) => [name, relationshipCount])).toEqual([
			['Ana', 2],
			['Bo', 1],
			['Cy', 4]
		]);
	});
});

describe('the viewport refit camera', () => {
	const layout = { width: 800, height: 600 };
	const reference = { zoom: 1.2, panX: 10, panY: -20 };

	it('is the identity at the layout size', () => {
		expect(cameraForSize({ reference, layout, live: layout })).toEqual(reference);
	});

	it.each([
		[{ width: 400, height: 300 }, 0.5],
		[{ width: 400, height: 600 }, 0.5],
		[{ width: 1600, height: 600 }, 1],
		[{ width: 1600, height: 1200 }, 2]
	])('scales zoom and pan by the smaller ratio at %o', (live, factor) => {
		expect(viewportFactor(layout, live)).toBeCloseTo(factor);
		const result = cameraForSize({ reference, layout, live });
		expect(result.zoom).toBeCloseTo(reference.zoom * factor);
		expect(result.panX).toBeCloseTo(reference.panX * factor);
		expect(result.panY).toBeCloseTo(reference.panY * factor);
	});

	it('restores the exact camera after any resize sequence back to the layout size', () => {
		const sizes = [
			{ width: 400, height: 600 },
			{ width: 800, height: 300 },
			{ width: 1300, height: 90 },
			layout
		];
		let shown = reference;
		for (const live of sizes) shown = cameraForSize({ reference, layout, live });
		expect(shown).toEqual(reference);
	});

	it('turns a camera set at a live size into a reference that shows it back', () => {
		const live = { width: 500, height: 450 };
		const camera = { zoom: 0.9, panX: 4, panY: 8 };
		const stored = referenceFromCamera({ camera, layout, live });
		const shown = cameraForSize({ reference: stored, layout, live });
		expect(shown.zoom).toBeCloseTo(camera.zoom);
		expect(shown.panX).toBeCloseTo(camera.panX);
		expect(shown.panY).toBeCloseTo(camera.panY);
	});

	it('ignores an unmeasured canvas', () => {
		const none = { width: 0, height: 0 };
		expect(viewportFactor(none, none)).toBe(1);
	});
});
