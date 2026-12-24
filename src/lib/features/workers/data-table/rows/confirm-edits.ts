import { tick } from 'svelte';
import { confirmWorkerRows } from '#lib/shared/ui/confirm-change.ts';

type ConfirmEditsOptions = {
	/** The Worker ids of the rows the filters show, in table order. */
	rowIds: () => string[];
	viewport: () => HTMLElement | null;
	showRow: (index: number, workerId: string) => void;
};

/** 4.20 / 11.13: confirm visible changed or restored rows once after a successful refresh. */
export function createConfirmEdits({ rowIds, viewport, showRow }: ConfirmEditsOptions) {
	return (workerIds: readonly string[]) => {
		const visibleIds = new Set(rowIds());
		let outsideFiltersCount = 0;
		let firstOffscreenId: string | null = null;
		const toFlash: string[] = [];

		for (const id of workerIds) {
			if (!visibleIds.has(id)) {
				outsideFiltersCount += 1;
				continue;
			}
			const mounted = viewport()?.querySelector<HTMLElement>(
				`tr[data-worker-id="${CSS.escape(id)}"]`
			);
			if (mounted) {
				toFlash.push(id);
			} else if (firstOffscreenId === null) {
				firstOffscreenId = id;
			}
		}

		if (toFlash.length > 0) {
			void tick().then(() => confirmWorkerRows(viewport(), toFlash));
		}

		const targetId = firstOffscreenId;
		const showEditedWorker = targetId
			? () => {
					const index = rowIds().indexOf(targetId);
					if (index >= 0) showRow(index, targetId);
				}
			: null;

		return { outsideFiltersCount, showEditedWorker };
	};
}
