/**
 * Async solver lifecycle controller for the mapping view. Tracks worksite identity,
 * graph revision, layout config, and enablement so stale or cross-worksite replies
 * can never paint onto the canvas.
 */
import { untrack } from 'svelte';
import type { MapSolverClient, SolveGraphResult } from '../solver/solver-client.ts';
import type { LayoutConfig, LayoutScene, NetworkGraph } from '../solver/types.ts';

export type MapSolverStatus = 'idle' | 'solving' | 'ready' | 'error';

export interface MapSolverControllerHost {
	solver: MapSolverClient;
	worksiteId: () => string;
	graphRevision: () => string;
	graph: () => NetworkGraph;
	config: () => LayoutConfig;
	enabled?: () => boolean;
}

export interface MapSolverController {
	readonly scene: LayoutScene | undefined;
	readonly sceneWorksiteId: string;
	readonly sceneKey: string;
	readonly winnerIndex: number | undefined;
	readonly status: MapSolverStatus;
	readonly error: string | undefined;
	readonly solveCount: number;
	sync(): void;
	dispose(): void;
}

/** Matches `PlanCache.key` verbatim so controller dedupe aligns with the worker cache. */
function buildSolveKey(worksiteId: string, graphRevision: string, config: LayoutConfig): string {
	return JSON.stringify([
		worksiteId,
		graphRevision,
		config.grouping_keys,
		config.bridge_gravity,
		config.lane_spacing,
		config.seed,
		config.grouping_keys.length ? null : (config.free_aspect ?? 1.75)
	]);
}

export function createMapSolverController(host: MapSolverControllerHost): MapSolverController {
	let scene = $state<LayoutScene | undefined>(undefined);
	let sceneWorksiteId = $state('');
	let sceneKey = $state('');
	let winnerIndex = $state<number | undefined>(undefined);
	let status = $state<MapSolverStatus>('idle');
	let error = $state<string | undefined>(undefined);
	let solveCount = $state(0);

	// Plain locals so effect writes never feed back into effect tracking.
	let activeWorksiteId = '';
	let activeKey = '';
	let latestSeq = 0;
	let disposed = false;

	function clearScene(): void {
		scene = undefined;
		sceneWorksiteId = '';
		sceneKey = '';
		winnerIndex = undefined;
		error = undefined;
	}

	function handleError(seq: number, capturedWorksiteId: string, err: unknown): void {
		if (seq !== latestSeq || disposed || host.worksiteId() !== capturedWorksiteId) return;
		if (sceneWorksiteId !== capturedWorksiteId) {
			clearScene();
		}
		error = err instanceof Error ? err.message : String(err);
		status = 'error';
	}

	function sync(): void {
		if (disposed) return;

		const enabled = host.enabled ? host.enabled() : true;
		const worksiteId = host.worksiteId();
		const graphRevision = host.graphRevision();
		const config = host.config();
		const configSnapshot: LayoutConfig = {
			...config,
			grouping_keys: [...config.grouping_keys]
		};
		const requestKey = buildSolveKey(worksiteId, graphRevision, configSnapshot);

		if (worksiteId !== activeWorksiteId) {
			activeWorksiteId = worksiteId;
			activeKey = '';
			latestSeq += 1;
			clearScene();
			status = 'idle';
		}

		if (!enabled) {
			if (activeKey !== '') {
				activeKey = '';
				latestSeq += 1;
			}
			status = 'idle';
			return;
		}

		if (requestKey === activeKey) return;

		activeKey = requestKey;
		const seq = ++latestSeq;
		const capturedWorksiteId = worksiteId;
		const capturedKey = requestKey;

		status = 'solving';
		error = undefined;

		untrack(() => {
			const graph = host.graph();
			solveCount += 1;
			let pending: Promise<SolveGraphResult>;
			try {
				pending = host.solver.solveGraph(capturedWorksiteId, graphRevision, graph, configSnapshot);
			} catch (err) {
				handleError(seq, capturedWorksiteId, err);
				return;
			}
			pending.then(
				(result) => {
					if (seq !== latestSeq || disposed || host.worksiteId() !== capturedWorksiteId) return;
					scene = result.scene;
					sceneWorksiteId = capturedWorksiteId;
					sceneKey = capturedKey;
					winnerIndex =
						result.candidates.find((candidate) => candidate.scene === result.scene)?.report.index ??
						result.candidates.find((candidate) => candidate.report.decision === 'Selected')?.report
							.index;
					error = undefined;
					status = 'ready';
				},
				(err: unknown) => {
					handleError(seq, capturedWorksiteId, err);
				}
			);
		});
	}

	function dispose(): void {
		if (disposed) return;
		disposed = true;
		latestSeq += 1;
		host.solver.dispose();
	}

	$effect(() => {
		sync();
	});

	return {
		get scene() {
			return scene;
		},
		get sceneWorksiteId() {
			return sceneWorksiteId;
		},
		get sceneKey() {
			return sceneKey;
		},
		get winnerIndex() {
			return winnerIndex;
		},
		get status() {
			return status;
		},
		get error() {
			return error;
		},
		get solveCount() {
			return solveCount;
		},
		sync,
		dispose
	};
}
