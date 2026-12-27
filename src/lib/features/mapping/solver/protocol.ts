import type { Candidate } from './composition.ts';
import type { LayoutConfig, LayoutScene, NetworkGraph } from './types.ts';

export interface SolveGraphRequest {
	type: 'solve_graph';
	requestId: number;
	worksiteId: string;
	graphRevision: string;
	graph: NetworkGraph;
	config: LayoutConfig;
}

export type EngineRequest = SolveGraphRequest;

export interface EngineReady {
	type: 'ready';
}

export interface SceneResponse {
	type: 'scene';
	requestId: number;
	scene: LayoutScene;
	candidates: Candidate[];
	elapsedMs: number;
}

export interface EngineFailure {
	type: 'error';
	requestId?: number;
	message: string;
}

export type EngineResponse = EngineReady | SceneResponse | EngineFailure;

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === 'object' && value !== null;
}

export function isEngineRequest(value: unknown): value is EngineRequest {
	if (!isRecord(value) || typeof value.type !== 'string') return false;
	if (value.type === 'solve_graph') {
		return (
			typeof value.requestId === 'number' &&
			typeof value.worksiteId === 'string' &&
			typeof value.graphRevision === 'string' &&
			isRecord(value.graph) &&
			isRecord(value.config)
		);
	}
	return false;
}

export function isEngineReady(value: unknown): value is EngineReady {
	return isRecord(value) && value.type === 'ready';
}

export function isSceneResponse(value: unknown): value is SceneResponse {
	return (
		isRecord(value) &&
		value.type === 'scene' &&
		typeof value.requestId === 'number' &&
		isRecord(value.scene) &&
		Array.isArray(value.candidates) &&
		typeof value.elapsedMs === 'number'
	);
}

export function isEngineFailure(value: unknown): value is EngineFailure {
	return (
		isRecord(value) &&
		value.type === 'error' &&
		typeof value.message === 'string' &&
		(value.requestId === undefined || typeof value.requestId === 'number')
	);
}
