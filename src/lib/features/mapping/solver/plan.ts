import { auditScales, comparePlans, needsSeparation, variants, type Plan } from './composition.ts';
import type { LayoutConfig, LayoutScene } from './types.ts';
import { dots_stuck_json, solve_graph_json } from './wasm/wobble_map_engine.js';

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

/**
 * The app's plans for one graph. Variant zero is solved here; `alternative` may solve the others
 * elsewhere, and they are compared in the same order however they finish.
 */
export async function planCandidates(
	graphJson: string,
	count: number,
	config: LayoutConfig,
	alternative: (job: Job) => Promise<Solved>
) {
	const indices = count === 0 ? [0] : variants(count, !config.grouping_keys.length);
	const solveAll = async (solveConfig: LayoutConfig) => {
		const others = indices
			.slice(1)
			.reverse()
			.map((index) => alternative({ graphJson, config: solveConfig, index }));
		const original = evaluate({ graphJson, config: solveConfig, index: 0 });
		return [original, ...(await Promise.all(others)).reverse()];
	};
	// Placement costs a fraction of a solve. When it already shows that no plan can come out
	// clean, skip straight to moving the dots apart. Smaller Worksites are not worth the look.
	const stuck =
		count >= 1000 &&
		config.grouping_keys.length > 0 &&
		indices.every((index) =>
			dots_stuck_json(graphJson, JSON.stringify({ ...config, composition: index }))
		);
	let planned = await solveAll(stuck ? { ...config, separate_dots: true } : config);
	let candidates = comparePlans(planned);
	if (!stuck && needsSeparation(candidates)) {
		planned = await solveAll({ ...config, separate_dots: true });
		candidates = comparePlans(planned);
	}
	return { candidates, characters: planned.reduce((sum, p) => sum + p.characters, 0) };
}
