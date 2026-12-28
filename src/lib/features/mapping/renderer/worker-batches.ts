// A batch may paint all its halos, then all its terminals, then its dots.
// Overlapping workers must therefore land in strictly increasing batches.
export interface WorkerMark {
	id: string;
	x: number;
	y: number;
	r: number;
	halo: number;
	fill: string;
	outline: boolean;
}

interface Batch {
	marks: WorkerMark[];
	colors: Map<string, WorkerMark[]>;
	outlines: WorkerMark[];
}

export class WorkerBatches {
	readonly layers: Batch[] = [];
	private nextLayer = new Map<number, number>();
	private cellsPerUnit: number;
	private padding: number;

	constructor(zoom: number, dpr: number) {
		this.cellsPerUnit = zoom / 10;
		// Include terminal cap overhang, outline and a device pixel of antialiasing.
		this.padding = (1.5 + 1 / dpr) / zoom;
	}

	add(mark: WorkerMark) {
		const extent = mark.halo + this.padding;
		const left = Math.floor((mark.x - extent) * this.cellsPerUnit);
		const right = Math.floor((mark.x + extent) * this.cellsPerUnit);
		const top = Math.floor((mark.y - extent) * this.cellsPerUnit);
		const bottom = Math.floor((mark.y + extent) * this.cellsPerUnit);
		// A hash collision only separates two more workers. Cell occupancy is
		// conservative, so no pairwise comparisons or per-cell lists are needed.
		let layer = 0;
		for (let y = top; y <= bottom; y++) {
			for (let x = left; x <= right; x++) {
				layer = Math.max(layer, this.nextLayer.get(y * 65536 + x) ?? 0);
			}
		}
		for (let y = top; y <= bottom; y++) {
			for (let x = left; x <= right; x++) this.nextLayer.set(y * 65536 + x, layer + 1);
		}
		const batch = (this.layers[layer] ??= { marks: [], colors: new Map(), outlines: [] });
		batch.marks.push(mark);
		let color = batch.colors.get(mark.fill);
		if (!color) batch.colors.set(mark.fill, (color = []));
		color.push(mark);
		if (mark.outline) batch.outlines.push(mark);
	}
}

export function circles(ctx: CanvasRenderingContext2D, marks: WorkerMark[], size: 'halo' | 'r') {
	ctx.beginPath();
	for (const mark of marks) {
		const radius = mark[size];
		ctx.moveTo(mark.x + radius, mark.y);
		ctx.arc(mark.x, mark.y, radius, 0, Math.PI * 2);
	}
}
