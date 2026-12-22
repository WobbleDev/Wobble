/** One drag starts from the painted widths, including any spare room shared by auto-fit. */
export type ColumnMeasurement = { id: string; width: number; min: number };

export function resizeColumns(
	columns: readonly ColumnMeasurement[],
	id: string,
	delta: number,
	frame: number
) {
	const index = columns.findIndex((c) => c.id === id);
	const current = columns[index];
	if (!current) return null;
	const widths: Record<string, number> = Object.fromEntries(columns.map((c) => [c.id, c.width]));
	const total = columns.reduce((sum, c) => sum + c.width, 0);
	// Leave room to read the unpinned columns even with a very long name.
	const max = id === 'name' ? Math.max(current.width, frame * 0.4) : Math.max(current.width, frame);
	const next = columns[index + 1];
	const min = next ? current.min : Math.max(current.min, current.width + frame - total);
	const change = Math.max(min, Math.min(max, current.width + delta)) - current.width;
	widths[id] = current.width + change;
	// Shrinking a fitted table gives the space to the next column. Expanding
	// never squeezes values below their readable floor.
	const transfer = next
		? Math.min(next.width - next.min, change > 0 ? change : Math.min(0, total + change - frame))
		: 0;
	if (next) widths[next.id] = next.width - transfer;
	return { widths, total: total + change - transfer, change };
}
