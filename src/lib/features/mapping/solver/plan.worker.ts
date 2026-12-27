import init from './wasm/wobble_map_engine.js';
import { evaluate, type Job } from './plan.ts';

const ready = init();

self.onmessage = async ({ data }: MessageEvent<Job>) => {
	try {
		await ready;
		self.postMessage(evaluate(data));
	} catch (error) {
		self.postMessage({ error: String(error) });
	}
};
