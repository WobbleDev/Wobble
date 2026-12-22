/**
 * The whole scene, prepared without a page: six kinds of map, each complete and repeatable.
 * Text sizes are estimates here; the page passes measured ones.
 */
// @module-tag mapping
import { describe, expect, it } from 'vitest';
import {
	cliquesWorksite,
	modularWorksite,
	ringWorksite,
	sixGroupWorksite,
	type CompositionWorksite
} from '../../../../../e2e/mapping-composition-dataset.ts';
import { worksiteGraph } from '#lib/testing/mapping/composition-worksite-fixture.ts';
import { groupGapDefault } from '../layout/graph-group-physics.ts';
import { labelledWorkerIds, noAnswerWords } from '../map-view-model.ts';
import { nodeRadius } from './geometry.ts';
import { createSceneEngine, sceneFrame, sceneText, type SceneInput } from './scene.ts';
import { estimateTextSnapshot } from './text.ts';

/** Nobody is related to anyone, so nothing but the layout keeps them apart. */
const disconnected: CompositionWorksite = {
	attributes: [],
	workers: Array.from({ length: 9 }, (_, i) => ({ name: `Apart ${i + 1}`, attributes: {} })),
	relationships: []
};
const longLabels = (): CompositionWorksite => {
	const six = sixGroupWorksite();
	return {
		...six,
		workers: six.workers.map((worker, i) => ({
			...worker,
			name: `Coordinadora Suplente de Organización ${i + 1}`
		}))
	};
};

const cases: Record<
	string,
	{ worksite: CompositionWorksite; group?: string; subGroup?: string; composed: string }
> = {
	free: { worksite: cliquesWorksite(), composed: 'none' },
	disconnected: { worksite: disconnected, composed: 'none' },
	grouped: { worksite: sixGroupWorksite(), group: 'Department', composed: 'full' },
	'sub-grouped': {
		worksite: ringWorksite(),
		group: 'Department',
		subGroup: 'Role',
		composed: 'full'
	},
	dense: { worksite: modularWorksite(), group: 'Department', composed: 'full' },
	'long labels': { worksite: longLabels(), group: 'Department', composed: 'full' }
};

function inputOf(name: string, change: Partial<SceneInput> = {}): SceneInput {
	const { worksite, group, subGroup } = cases[name]!;
	const graph = worksiteGraph(worksite);
	const input = {
		mode: group ? ('grouped' as const) : ('free' as const),
		nodes: graph.nodes,
		links: graph.links,
		groupingAttribute: group ? graph.attributes.get(group) : undefined,
		subGroupingAttribute: subGroup ? graph.attributes.get(subGroup) : undefined,
		noAnswer: noAnswerWords,
		gap: groupGapDefault,
		canvas: { width: 1600, height: 1000 },
		free: { width: 1600, height: 900 },
		reserved: [],
		restingNameIds: labelledWorkerIds(graph.nodes, {}),
		...change
	};
	const { names, headings } = sceneText(input);
	return { text: estimateTextSnapshot(names, headings), ...input };
}

describe.each(Object.keys(cases))('a %s map', (name) => {
	const input = inputOf(name);
	const engine = createSceneEngine();
	const scene = engine.prepare(input);

	it('holds every Worker, region and Relationship', () => {
		expect(scene.composed).toBe(cases[name]!.composed);
		expect([...scene.arrangement.positions.keys()].sort()).toEqual(
			input.nodes.map((node) => node.id).sort()
		);
		for (const { x, y } of scene.arrangement.positions.values()) {
			expect(Number.isFinite(x) && Number.isFinite(y)).toBe(true);
		}
		const headings = sceneText(input).headings.map((heading) => heading.key);
		if (scene.composed === 'full') {
			expect([...scene.arrangement.composition!.headings.keys()].sort()).toEqual(headings.sort());
			const drawn = scene.arrangement.routes;
			if (drawn) expect(drawn.size).toBe(input.links.length);
		}
	});

	it('keeps the dots apart and inside the frame', () => {
		const dots = input.nodes.map((node) => ({
			...scene.arrangement.positions.get(node.id)!,
			r: nodeRadius(node.relationshipCount)
		}));
		dots.forEach((a, i) => {
			for (const b of dots.slice(i + 1)) {
				expect(Math.hypot(a.x - b.x, a.y - b.y)).toBeGreaterThanOrEqual(a.r + b.r);
			}
		});
		const frame = sceneFrame({
			arrangement: scene.arrangement,
			composed: scene.composed,
			grouped: input.groupingAttribute !== undefined,
			visibleNodes: input.nodes,
			radiusFor: (node) => nodeRadius(node.relationshipCount),
			labelGap: 6
		})!;
		for (const dot of dots) {
			expect(dot.x - dot.r).toBeGreaterThanOrEqual(frame.x);
			expect(dot.x + dot.r).toBeLessThanOrEqual(frame.x + frame.width);
			expect(dot.y - dot.r).toBeGreaterThanOrEqual(frame.y);
			expect(dot.y + dot.r).toBeLessThanOrEqual(frame.y + frame.height);
		}
	});

	it('is the same scene for the same input, and solved once', () => {
		const solves = engine.solves;
		expect(engine.prepare(inputOf(name)).revision).toBe(scene.revision);
		expect(engine.solves).toBe(solves);

		const again = createSceneEngine().prepare(inputOf(name));
		expect(again.arrangement.positions).toEqual(scene.arrangement.positions);
		expect(again.arrangement.regions).toEqual(scene.arrangement.regions);
		expect(again.arrangement.routes).toEqual(scene.arrangement.routes);
		expect(again.arrangement.composition?.names).toEqual(scene.arrangement.composition?.names);
		expect(again.arrangement.composition?.headings).toEqual(
			scene.arrangement.composition?.headings
		);
	});
});

describe('what changes a scene', () => {
	it('a renamed Worker, a wider gap or a smaller canvas does', () => {
		const engine = createSceneEngine();
		const input = inputOf('grouped');
		const first = engine.prepare(input).revision;
		const renamed = input.nodes.map((node, i) => (i === 0 ? { ...node, name: 'Renamed' } : node));
		for (const change of [
			{ nodes: renamed },
			{ gap: groupGapDefault * 2 },
			{ canvas: { width: 1024, height: 640 }, free: { width: 1024, height: 540 } }
		]) {
			expect(engine.prepare(inputOf('grouped', change)).revision).not.toBe(first);
		}
	});

	it('without text sizes a Grouped map keeps its plain layout', () => {
		const scene = createSceneEngine().prepare({ ...inputOf('grouped'), text: undefined });
		expect(scene.composed).toBe('none');
		expect(scene.arrangement.positions.size).toBe(inputOf('grouped').nodes.length);
	});
});
