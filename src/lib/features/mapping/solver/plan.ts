import { auditScales, type Plan } from './composition.ts';
import type { LayoutConfig, LayoutScene } from './types.ts';
import { solve_graph_json } from './wasm/wobble_map_engine.js';

export interface Job {
	graphJson: string;
	config: LayoutConfig;
	index: number;
}

export type Solved = Plan & { characters: number };

export function evaluate({ graphJson, config, index }: Job): Solved {
	const raw = solve_graph_json(graphJson, JSON.stringify({ ...config, composition: index }));
	const scene = JSON.parse(raw) as LayoutScene & { error?: string };
	if (scene.error) throw new Error(scene.error);
	return { index, scene, scales: auditScales(scene), characters: raw.length };
}
