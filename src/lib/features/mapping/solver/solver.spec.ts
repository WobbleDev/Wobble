// @module-tag mapping
import { readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { beforeAll, describe, expect, it } from 'vitest';
import { rank, variants } from './composition.ts';
import { evaluate, planCandidates } from './plan.ts';
import { PlanCache } from './plan-cache.ts';
import { DEFAULT_LAYOUT_CONFIG } from './solver-client.ts';
import type { LayoutConfig, NetworkGraph } from './types.ts';
import { dots_stuck_json, initSync } from './wasm/wobble_map_engine.js';

const here = dirname(fileURLToPath(import.meta.url));
const wasmPath = resolve(here, 'wasm', 'wobble_map_engine_bg.wasm');

// The plans the app's solver Worker would make, all solved on this thread.
async function solve(graph: NetworkGraph, config: LayoutConfig) {
	const { candidates } = await planCandidates(
		JSON.stringify(graph),
		graph.nodes.length,
		config,
		async (job) => evaluate(job)
	);
	return rank(candidates);
}

export function syntheticFreeGraph(): NetworkGraph {
	return {
		id: 'synthetic-free-m1',
		label: 'Synthetic M1',
		description: 'Small synthetic graph for cross-environment parity checks',
		attribute_defs: [
			{ key: 'dept', label: 'Department', values: ['North', 'South'] },
			{ key: 'shift', label: 'Shift', values: ['Day', 'Night'] }
		],
		default_grouping: [],
		nodes: [
			{
				id: 'w1',
				name: 'Alex',
				assessment: 'leader',
				languages: ['en'],
				attributes: { dept: 'North', shift: 'Day' }
			},
			{
				id: 'w2',
				name: 'Blair',
				assessment: 'activist',
				languages: ['en'],
				attributes: { dept: 'North', shift: 'Day' }
			},
			{
				id: 'w3',
				name: 'Casey',
				assessment: 'supporter',
				languages: ['es'],
				attributes: { dept: 'North', shift: 'Night' }
			},
			{
				id: 'w4',
				name: 'Devon',
				assessment: 'disengaged',
				languages: ['en'],
				attributes: { dept: 'South', shift: 'Day' }
			},
			{
				id: 'w5',
				name: 'Ellis',
				assessment: 'hostile',
				languages: ['en'],
				attributes: { dept: 'South', shift: 'Night' }
			},
			{
				id: 'w6',
				name: 'Finley',
				assessment: 'unassessed',
				languages: ['es'],
				attributes: { dept: 'South', shift: 'Night' }
			},
			{
				id: 'w7',
				name: 'Gray',
				assessment: 'supporter',
				languages: [],
				attributes: { dept: null, shift: null }
			}
		],
		edges: [
			{ source: 'w1', target: 'w2', weight: 1, kind: 'tie' },
			{ source: 'w1', target: 'w3', weight: 1, kind: 'tie' },
			{ source: 'w2', target: 'w3', weight: 1, kind: 'tie' },
			{ source: 'w1', target: 'w4', weight: 1, kind: 'tie' },
			{ source: 'w4', target: 'w5', weight: 1, kind: 'tie' },
			{ source: 'w5', target: 'w6', weight: 1, kind: 'tie' }
		]
	};
}

describe('map solver WASM + composition', () => {
	beforeAll(() => {
		initSync({ module: readFileSync(wasmPath) });
	});

	it('selects a deterministic valid Free candidate with intact positions, bounds and routes', async () => {
		const graph = syntheticFreeGraph();
		const config: LayoutConfig = {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: [],
			free_aspect: 1.75
		};
		const first = await solve(graph, config);
		const second = await solve(graph, config);

		expect(first.candidates.map((c) => c.report.index)).toEqual(variants(graph.nodes.length, true));
		expect(first.winner.report.index).toBe(second.winner.report.index);
		expect(first.winner.scene.bounds).toEqual(second.winner.scene.bounds);
		expect(first.winner.scene.nodes).toEqual(second.winner.scene.nodes);
		expect(first.winner.scene.edges).toEqual(second.winner.scene.edges);
		expect(first.winner.scene.telemetry.node_overlaps).toBe(0);
		expect(first.winner.scene.nodes).toHaveLength(7);
		expect(first.winner.scene.edges).toHaveLength(6);
		expect(first.winner.scene.nodes.find((n) => n.id === 'w7')?.degree).toBe(0);
	});

	it('moves dots apart when every grouped plan leaves them covering each other', async () => {
		const assessments = ['unassessed', 'leader', 'activist', 'supporter'] as const;
		const nodes = Array.from({ length: 1000 }, (_, i) => ({
			id: `w${i}`,
			name: `Worker ${i}`,
			assessment: assessments[i % assessments.length]!,
			languages: ['en'],
			attributes: {
				dept: `Department ${i % 10 < 3 ? 0 : 1 + (i % 11)}`,
				shift: `Shift ${i % 2}`
			}
		}));
		const edges = nodes.slice(1).flatMap((node, at) => {
			const i = at + 1;
			const other = nodes[i % 11 === 0 ? Math.floor(i / 3) : i - 1]!;
			return i % 7 ? [{ source: node.id, target: other.id, weight: 1, kind: 'coworker' }] : [];
		});
		const graph: NetworkGraph = { ...syntheticFreeGraph(), nodes, edges };
		const config = { ...DEFAULT_LAYOUT_CONFIG, grouping_keys: ['dept', 'shift'] };
		const json = JSON.stringify(graph);
		for (const composition of [0, 2]) {
			expect(dots_stuck_json(json, JSON.stringify({ ...config, composition }))).toBe(true);
		}
		const { winner } = await solve(graph, config);
		expect(winner.scene.config.separate_dots).toBe(true);
		expect(winner.scene.telemetry.node_overlaps).toBe(0);
		expect(winner.scene.nodes).toHaveLength(1000);
	});

	it('handles empty graphs cleanly', async () => {
		const empty: NetworkGraph = {
			id: 'empty',
			label: 'Empty',
			description: '',
			attribute_defs: [],
			default_grouping: [],
			nodes: [],
			edges: []
		};
		const config: LayoutConfig = {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: []
		};
		const { winner } = await solve(empty, config);
		expect(winner.scene.nodes).toEqual([]);
		expect(winner.scene.edges).toEqual([]);
	});

	it('keys plan cache by worksite, graph revision and layout inputs', () => {
		const cache = new PlanCache();
		const freeA = cache.key('site-1', 'rev-1', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: [],
			free_aspect: 1.5
		});
		const freeB = cache.key('site-2', 'rev-1', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: [],
			free_aspect: 1.5
		});
		const freeRev2 = cache.key('site-1', 'rev-2', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: [],
			free_aspect: 1.5
		});
		const freeWide = cache.key('site-1', 'rev-1', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: [],
			free_aspect: 2.0
		});
		const groupedA = cache.key('site-1', 'rev-1', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: ['dept'],
			free_aspect: 1.5
		});
		const groupedWide = cache.key('site-1', 'rev-1', {
			...DEFAULT_LAYOUT_CONFIG,
			grouping_keys: ['dept'],
			free_aspect: 2.0
		});

		expect(freeA).not.toBe(freeB);
		expect(freeA).not.toBe(freeRev2);
		expect(freeA).not.toBe(freeWide);
		expect(freeA).not.toBe(groupedA);
		// Grouped layouts ignore free_aspect in the cache key.
		expect(groupedA).toBe(groupedWide);
	});
});
