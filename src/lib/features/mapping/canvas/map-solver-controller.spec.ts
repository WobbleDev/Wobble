// @module-tag mapping
import { describe, expect, it, vi } from 'vitest';
import type { Candidate } from '../solver/composition.ts';
import type { MapSolverClient, SolveGraphResult } from '../solver/solver-client.ts';
import type { LayoutConfig, LayoutScene, NetworkGraph } from '../solver/types.ts';
import { createMapSolverController } from './map-solver-controller.svelte.ts';

interface Deferred<T> {
	promise: Promise<T>;
	resolve: (value: T) => void;
	reject: (error: Error) => void;
}

function deferred<T>(): Deferred<T> {
	let resolve!: (value: T) => void;
	let reject!: (error: Error) => void;
	const promise = new Promise<T>((res, rej) => {
		resolve = res;
		reject = rej;
	});
	return { promise, resolve, reject };
}

function makeScene(dataset: string): LayoutScene {
	return {
		dataset,
		config: { grouping_keys: [], bridge_gravity: 0.9, lane_spacing: 7.2, seed: 42 },
		bounds: [0, 0, 100, 100],
		nodes: [],
		hulls: [],
		guide_rings: [],
		edges: [],
		concourses: [],
		labels: [],
		profile: {
			scale_regime: 'micro',
			skew_ratio: 1,
			bridge_ratio: 0,
			isolate_ratio: 0,
			unassessed_ratio: 0,
			avg_degree: 0,
			adaptations: []
		},
		telemetry: {
			dataset,
			solve_ms: 1,
			node_count: 0,
			edge_count: 0,
			cross_group_edges: 0,
			hull_count: 0,
			node_overlaps: 0,
			label_overlaps: 0,
			edge_crossings: 0,
			intra_crossings: 0,
			inter_crossings: 0,
			min_crossing_angle_deg: 0,
			fit_zoom: 1,
			members_outside_hull: 0,
			foreign_in_hull: 0,
			l2_sibling_overlap: 0,
			p50_spacing_ratio: 1,
			label_ov_fit: 0,
			top_hubs_labeled: 0,
			top_hubs_total: 0,
			reached_count: 0,
			stage_ms: [0, 0, 0, 0]
		}
	};
}

function makeResult(dataset: string, winnerIdx = 1, useSelectedFallback = false): SolveGraphResult {
	const scene = makeScene(dataset);
	const other = makeScene(`${dataset}-other`);
	const candidates = [
		{
			scene: other,
			report: { index: 0, decision: 'Lower score' }
		},
		{
			scene: useSelectedFallback ? makeScene(`${dataset}-clone`) : scene,
			report: { index: winnerIdx, decision: 'Selected' }
		}
	] as unknown as Candidate[];
	return { scene, candidates, elapsedMs: 12 };
}

function makeGraph(id: string): NetworkGraph {
	return {
		id,
		label: id,
		description: '',
		attribute_defs: [],
		default_grouping: [],
		nodes: [],
		edges: []
	};
}

function flushMicrotasks(): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve, 0));
}

function setup(
	initial: {
		worksiteId?: string;
		graphRevision?: string;
		config?: LayoutConfig;
		enabled?: boolean;
	} = {}
) {
	const calls: Array<{
		worksiteId: string;
		graphRevision: string;
		config: LayoutConfig;
		deferred: Deferred<SolveGraphResult>;
	}> = [];
	const disposeSpy = vi.fn();
	const solver: MapSolverClient = {
		solveGraph(worksiteId, graphRevision, _graph, config) {
			const entry = deferred<SolveGraphResult>();
			calls.push({ worksiteId, graphRevision, config, deferred: entry });
			return entry.promise;
		},
		dispose: disposeSpy
	};

	const state = {
		worksiteId: initial.worksiteId ?? 'ws-1',
		graphRevision: initial.graphRevision ?? 'rev-1',
		config: initial.config ?? {
			grouping_keys: [],
			bridge_gravity: 0.9,
			lane_spacing: 7.2,
			seed: 42
		},
		enabled: initial.enabled ?? true
	};

	const controller = createMapSolverController({
		solver,
		worksiteId: () => state.worksiteId,
		graphRevision: () => state.graphRevision,
		graph: () => makeGraph(state.worksiteId),
		config: () => state.config,
		enabled: () => state.enabled
	});

	return { controller, state, calls, disposeSpy };
}

describe('createMapSolverController', () => {
	it('solves on mount and exposes scene, winnerIndex, status and sceneWorksiteId', async () => {
		const { controller, calls } = setup();
		controller.sync();

		expect(controller.status).toBe('solving');
		expect(controller.solveCount).toBe(1);
		expect(calls).toHaveLength(1);

		const result = makeResult('ws-1-rev-1', 2);
		calls[0].deferred.resolve(result);
		await flushMicrotasks();

		expect(controller.status).toBe('ready');
		expect(controller.scene).toBe(result.scene);
		expect(controller.sceneWorksiteId).toBe('ws-1');
		expect(controller.winnerIndex).toBe(2);
		expect(controller.error).toBeUndefined();
		expect(controller.sceneKey).toContain('ws-1');
	});

	it('falls back to Selected candidate index when result.scene is a distinct reference', async () => {
		const { controller, calls } = setup();
		controller.sync();
		calls[0].deferred.resolve(makeResult('ws-1-rev-1', 1, true));
		await flushMicrotasks();

		expect(controller.status).toBe('ready');
		expect(controller.winnerIndex).toBe(1);
	});

	it('re-solves and updates scene when a tie changes the graphRevision', async () => {
		const { controller, state, calls } = setup();
		controller.sync();
		calls[0].deferred.resolve(makeResult('tie-a', 0));
		await flushMicrotasks();
		expect(controller.scene?.dataset).toBe('tie-a');

		state.graphRevision = 'rev-2';
		controller.sync();
		expect(controller.status).toBe('solving');
		expect(controller.solveCount).toBe(2);

		const next = makeResult('tie-b', 2);
		calls[1].deferred.resolve(next);
		await flushMicrotasks();

		expect(controller.status).toBe('ready');
		expect(controller.scene).toBe(next.scene);
		expect(controller.winnerIndex).toBe(2);
	});

	it('clears the previous worksite immediately on switch and ignores late replies', async () => {
		const { controller, state, calls } = setup({ worksiteId: 'ws-a', graphRevision: 'rev-1' });
		controller.sync();
		calls[0].deferred.resolve(makeResult('ws-a-initial', 1));
		await flushMicrotasks();
		expect(controller.sceneWorksiteId).toBe('ws-a');

		// Start a second in-flight solve for ws-a.
		state.graphRevision = 'rev-2';
		controller.sync();
		expect(controller.status).toBe('solving');

		// Switch to ws-b while ws-a is in flight.
		state.worksiteId = 'ws-b';
		state.graphRevision = 'rev-1';
		controller.sync();

		expect(controller.scene).toBeUndefined();
		expect(controller.sceneWorksiteId).toBe('');
		expect(controller.sceneKey).toBe('');
		expect(controller.winnerIndex).toBeUndefined();
		expect(controller.status).toBe('solving');

		// Late reply from ws-a must be ignored completely.
		calls[1].deferred.resolve(makeResult('ws-a-stale', 2));
		await flushMicrotasks();
		expect(controller.scene).toBeUndefined();
		expect(controller.sceneWorksiteId).toBe('');
		expect(controller.status).toBe('solving');

		// ws-b resolves and paints cleanly.
		const wsB = makeResult('ws-b-ready', 0);
		calls[2].deferred.resolve(wsB);
		await flushMicrotasks();
		expect(controller.scene).toBe(wsB.scene);
		expect(controller.sceneWorksiteId).toBe('ws-b');
		expect(controller.status).toBe('ready');
	});

	it('keeps only the newest scene when replies arrive out of order', async () => {
		const { controller, state, calls } = setup({ worksiteId: 'ws-1', graphRevision: 'tie-a' });
		controller.sync();

		state.graphRevision = 'tie-b';
		controller.sync();
		expect(calls).toHaveLength(2);

		// Request 2 resolves first.
		const resultB = makeResult('tie-b', 2);
		calls[1].deferred.resolve(resultB);
		await flushMicrotasks();
		expect(controller.scene).toBe(resultB.scene);
		expect(controller.status).toBe('ready');

		// Request 1 resolves later and must be ignored.
		calls[0].deferred.resolve(makeResult('tie-a', 0));
		await flushMicrotasks();
		expect(controller.scene).toBe(resultB.scene);
		expect(controller.winnerIndex).toBe(2);
		expect(controller.status).toBe('ready');
	});

	it('sets error and never shows another worksite scene when the new worksite solve fails', async () => {
		const { controller, state, calls } = setup({ worksiteId: 'ws-a', graphRevision: 'rev-1' });
		controller.sync();
		calls[0].deferred.resolve(makeResult('ws-a', 1));
		await flushMicrotasks();
		expect(controller.scene?.dataset).toBe('ws-a');

		state.worksiteId = 'ws-b';
		controller.sync();
		expect(controller.scene).toBeUndefined();

		calls[1].deferred.reject(new Error('Solver crashed'));
		await flushMicrotasks();

		expect(controller.status).toBe('error');
		expect(controller.error).toBe('Solver crashed');
		expect(controller.scene).toBeUndefined();
		expect(controller.sceneWorksiteId).toBe('');
	});

	it('does not re-trigger redundant solves for identical inputs', async () => {
		const { controller, state, calls } = setup({
			config: { grouping_keys: ['dept'], bridge_gravity: 0.9, lane_spacing: 7.2, seed: 42 }
		});
		controller.sync();
		calls[0].deferred.resolve(makeResult('ws-1', 1));
		await flushMicrotasks();

		// New config object with identical values (plus ignored free_aspect for grouped maps).
		state.config = {
			grouping_keys: ['dept'],
			bridge_gravity: 0.9,
			lane_spacing: 7.2,
			seed: 42,
			free_aspect: 2.2
		};
		controller.sync();

		expect(calls).toHaveLength(1);
		expect(controller.solveCount).toBe(1);
	});

	it('disposes the solver and ignores replies after dispose', async () => {
		const { controller, calls, disposeSpy } = setup();
		controller.sync();
		controller.dispose();

		expect(disposeSpy).toHaveBeenCalledOnce();

		calls[0].deferred.resolve(makeResult('late', 1));
		await flushMicrotasks();
		expect(controller.scene).toBeUndefined();
		expect(controller.status).toBe('solving');
	});
});
