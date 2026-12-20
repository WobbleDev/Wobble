/**
 * Captures the originating row center for the desktop record panel opening motion (5.01).
 * Vertical offset is 8% of (rowCenterY - panelCenterY), clamped to [-16, 16] px.
 * Zero vertical offset when no originating row rect is available.
 */

export type RecordOrigin = {
	workerId: string;
	columnId: string;
	rowCenterY: number | null;
};

/** Pure calculation for the panel interior's starting vertical offset in px. */
export function recordOriginOffsetY(
	rowCenterY: number | null | undefined,
	panelCenterY: number
): number {
	if (rowCenterY === null || rowCenterY === undefined || !Number.isFinite(rowCenterY)) {
		return 0;
	}
	const raw = (rowCenterY - panelCenterY) * 0.08;
	return Math.max(-16, Math.min(16, Math.round(raw * 100) / 100));
}

export function createRecordOrigin() {
	let current = $state<RecordOrigin | null>(null);

	return {
		get current() {
			return current;
		},
		capture(workerId: string, columnId: string, rowElement: HTMLElement | null) {
			const rect = rowElement?.getBoundingClientRect();
			current = {
				workerId,
				columnId,
				rowCenterY: rect ? rect.top + rect.height / 2 : null
			};
		},
		clear() {
			current = null;
		}
	};
}

export type RecordOriginStore = ReturnType<typeof createRecordOrigin>;
