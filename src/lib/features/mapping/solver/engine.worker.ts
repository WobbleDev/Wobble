import { comparePlans, rank, variants, type Candidate } from './composition.ts';
import { evaluate, type Job, type Solved } from './plan.ts';
import { PlanCache } from './plan-cache.ts';
import {
	isEngineRequest,
	type EngineFailure,
	type EngineReady,
	type EngineResponse,
	type SceneResponse
} from './protocol.ts';
import type { LayoutConfig, NetworkGraph } from './types.ts';
import init from './wasm/wobble_map_engine.js';

interface EngineWorkerScope {
	onmessage: ((event: MessageEvent<unknown>) => void) | null;
	postMessage(message: EngineResponse): void;
}

const scope = self as unknown as EngineWorkerScope;

function describeError(error: unknown): string {
	return error instanceof Error ? error.message : String(error);
}

function postFailure(error: unknown, requestId?: number): void {
	const failure: EngineFailure =
		requestId === undefined
			? { type: 'error', message: describeError(error) }
			: { type: 'error', requestId, message: describeError(error) };
	scope.postMessage(failure);
}

const wasmReady = init();

const cache = new PlanCache();
const pending = new Map<string, Promise<Candidate[]>>();
const helpers = new Map<number, Worker>();
const busy = new Set<number>();
let parallel = typeof Worker !== 'undefined' && navigator.hardwareConcurrency >= 4;

// Only independent alternatives run concurrently. The owner always solves
// variant zero and compares in canonical order, regardless of finish order.
function dispatch(job: Job): Promise<Solved> {
	const index = job.index;
	if (!parallel || busy.has(index) || (index === 1 && navigator.hardwareConcurrency < 6)) {
		return Promise.resolve(evaluate(job));
	}
	busy.add(index);
	return new Promise<Solved>((resolve, reject) => {
		let worker = helpers.get(index);
		if (!worker) {
			worker = new Worker(new URL('./plan.worker.ts', import.meta.url), { type: 'module' });
			helpers.set(index, worker);
		}
		worker.onmessage = ({ data }: MessageEvent<Solved | { error: string }>) => {
			if ('error' in data) reject(new Error(data.error));
			else resolve(data);
		};
		worker.onerror = (event) => {
			event.preventDefault();
			reject(new Error(event.message));
		};
		worker.onmessageerror = () => reject(new Error('Could not read alternative'));
		worker.postMessage(job);
	})
		.catch((reason) => {
			console.warn('Solving alternatives locally', reason);
			helpers.get(index)?.terminate();
			helpers.delete(index);
			parallel = false;
			return evaluate(job);
		})
		.finally(() => {
			busy.delete(index);
			const worker = helpers.get(index);
			if (worker) worker.onmessage = worker.onerror = worker.onmessageerror = null;
		});
}

async function solve(
	worksiteId: string,
	graphRevision: string,
	graph: NetworkGraph,
	config: LayoutConfig
) {
	const key = cache.key(worksiteId, graphRevision, config);
	const hit = cache.get(key);
	if (hit) return rank(hit);
	let work = pending.get(key);
	if (!work) {
		work = (async () => {
			const count = graph.nodes.length;
			const graphJson = JSON.stringify(graph);
			const indices = count === 0 ? [0] : variants(count, !config.grouping_keys.length);
			const alternatives = indices
				.slice(1)
				.reverse()
				.map((index) => {
					const job: Job = { graphJson, config, index };
					return count >= 200 ? dispatch(job) : Promise.resolve(evaluate(job));
				});
			const original = evaluate({ graphJson, config, index: 0 });
			const planned = [original, ...(await Promise.all(alternatives)).reverse()];
			const candidates = comparePlans(planned);
			cache.put(
				key,
				candidates,
				planned.reduce((sum, p) => sum + p.characters, 0)
			);
			return candidates;
		})().finally(() => pending.delete(key));
		pending.set(key, work);
	}
	return rank(await work);
}

wasmReady.then(
	() => {
		const ready: EngineReady = { type: 'ready' };
		scope.postMessage(ready);
	},
	(error: unknown) => postFailure(error)
);

scope.onmessage = (event: MessageEvent<unknown>) => {
	const request = event.data;
	if (!isEngineRequest(request)) return;

	void (async () => {
		try {
			await wasmReady;

			if (request.type === 'solve_graph') {
				const startedAt = performance.now();
				const {
					winner: { scene },
					candidates
				} = await solve(request.worksiteId, request.graphRevision, request.graph, request.config);
				const elapsedMs = performance.now() - startedAt;
				const response: SceneResponse = {
					type: 'scene',
					requestId: request.requestId,
					scene,
					candidates,
					elapsedMs
				};
				scope.postMessage(response);
			}
		} catch (error) {
			postFailure(error, request.requestId);
		}
	})();
};
