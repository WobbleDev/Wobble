import type { Candidate } from './composition.ts';
import {
	isEngineFailure,
	isEngineReady,
	isSceneResponse,
	type SolveGraphRequest
} from './protocol.ts';
import type { LayoutConfig, LayoutScene, NetworkGraph } from './types.ts';

export const DEFAULT_LAYOUT_CONFIG: Omit<LayoutConfig, 'grouping_keys'> = {
	bridge_gravity: 0.9,
	lane_spacing: 7.2,
	seed: 42
};

export interface SolveGraphResult {
	scene: LayoutScene;
	candidates: Candidate[];
	elapsedMs: number;
}

export interface MapSolverClient {
	solveGraph(
		worksiteId: string,
		graphRevision: string,
		graph: NetworkGraph,
		config: LayoutConfig
	): Promise<SolveGraphResult>;
	dispose(): void;
}

interface PendingSolve {
	resolve: (result: SolveGraphResult) => void;
	reject: (error: Error) => void;
}

export function createMapSolver(): MapSolverClient {
	const worker = new Worker(new URL('./engine.worker.ts', import.meta.url), { type: 'module' });
	const pending = new Map<number, PendingSolve>();
	let nextRequestId = 1;
	let disposed = false;

	function rejectAll(error: Error): void {
		for (const entry of pending.values()) {
			entry.reject(error);
		}
		pending.clear();
	}

	worker.onmessage = (event: MessageEvent<unknown>) => {
		const message = event.data;
		if (isEngineReady(message)) return;

		if (isSceneResponse(message)) {
			const entry = pending.get(message.requestId);
			if (!entry) return;
			pending.delete(message.requestId);
			entry.resolve({
				scene: message.scene,
				candidates: message.candidates,
				elapsedMs: message.elapsedMs
			});
			return;
		}

		if (isEngineFailure(message)) {
			const error = new Error(message.message);
			if (message.requestId === undefined) {
				rejectAll(error);
				return;
			}
			const entry = pending.get(message.requestId);
			if (!entry) return;
			pending.delete(message.requestId);
			entry.reject(error);
		}
	};

	worker.onerror = (event: ErrorEvent) => {
		event.preventDefault();
		rejectAll(new Error(event.message || 'Map solver worker error'));
	};

	worker.onmessageerror = () => {
		rejectAll(new Error('Could not read map solver worker message'));
	};

	return {
		solveGraph(
			worksiteId: string,
			graphRevision: string,
			graph: NetworkGraph,
			config: LayoutConfig
		): Promise<SolveGraphResult> {
			if (disposed) {
				return Promise.reject(new Error('Map solver disposed'));
			}
			const requestId = nextRequestId++;
			const request: SolveGraphRequest = {
				type: 'solve_graph',
				requestId,
				worksiteId,
				graphRevision,
				graph,
				config
			};
			return new Promise<SolveGraphResult>((resolve, reject) => {
				pending.set(requestId, { resolve, reject });
				try {
					worker.postMessage(request);
				} catch (error) {
					pending.delete(requestId);
					reject(error instanceof Error ? error : new Error(String(error)));
				}
			});
		},
		dispose(): void {
			if (disposed) return;
			disposed = true;
			worker.terminate();
			rejectAll(new Error('Map solver disposed'));
		}
	};
}
