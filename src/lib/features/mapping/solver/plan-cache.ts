import type { Candidate } from './composition.ts';
import type { LayoutConfig } from './types.ts';

// Scoped to this worker's WASM instance and keyed by worksite + graph revision + layout config.
export class PlanCache {
	private entries = new Map<string, { plans: Candidate[]; weight: number }>();
	private used = 0;
	private readonly budget: number;
	private readonly capacity: number;

	constructor(budget = 16_000_000, capacity = 12) {
		this.budget = budget;
		this.capacity = capacity;
	}

	key(worksiteId: string, graphRevision: string, config: LayoutConfig) {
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

	get(key: string) {
		const entry = this.entries.get(key);
		if (!entry) return;
		this.entries.delete(key);
		this.entries.set(key, entry);
		return entry.plans;
	}

	// Serialized character count is a reproducible proxy for scene size.
	put(key: string, plans: Candidate[], weight: number) {
		const previous = this.entries.get(key);
		if (previous) {
			this.entries.delete(key);
			this.used -= previous.weight;
		}
		if (weight > this.budget) return;
		this.entries.set(key, { plans, weight });
		this.used += weight;
		while (this.used > this.budget || this.entries.size > this.capacity) {
			const [oldest, entry] = this.entries.entries().next().value!;
			this.entries.delete(oldest);
			this.used -= entry.weight;
		}
	}
}
