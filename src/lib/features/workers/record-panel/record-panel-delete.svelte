<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.ts';
	import type { EditNumber } from '#lib/client/call.ts';
	import type { Worker } from '#lib/domain-vocabulary.ts';
	import DeleteConfirmDialog from '../data-table/bulk-actions/delete-confirm-dialog.svelte';
	import { createDataTableActionState } from '../data-table/bulk-actions/action-state.svelte.ts';
	import { runSingleEdit } from '../data-table/bulk-actions/bulk-actions.ts';
	import type { DataTableEditReport } from '../data-table/features.ts';
	import { m } from '#lib/paraglide/messages.js';

	type Props = {
		worker: Worker;
		onDelete: (workerId: string) => Promise<EditNumber>;
		/** Reloads the Workers table; kept apart from `onDelete` so a reload failure is not a delete failure. */
		refresh: () => Promise<void>;
		/** Told once the deletion landed, with its Undo. */
		onReport: (report: DataTableEditReport) => void;
		/** Called before the write, while the row is still in the table, so focus can follow it. */
		onBeforeDelete?: (workerId: string) => void;
		/** Called once the deletion landed and the dialog has closed: the table takes focus back. */
		onAfterDelete?: () => void;
	};

	let { worker, onDelete, refresh, onReport, onBeforeDelete, onAfterDelete }: Props = $props();

	let alertOpen = $state(false);
	/** The deletion landed, so the closing dialog hands focus to the table. */
	let deleted = false;
	const deletion = createDataTableActionState();
	/** The refusal copy, complete for this Worker and the applied language. */
	const deleteFailed = $derived(m.workers_delete_worker_fallback({ worker: worker.name }));

	async function confirmDelete() {
		// Read now: the record leaves the table as the deletion lands.
		onBeforeDelete?.(worker.id);
		const outcome: { report?: DataTableEditReport } = {};
		await deletion.run(async () => {
			outcome.report = await runSingleEdit({
				workerId: worker.id,
				removes: true,
				workerName: worker.name,
				apply: () => onDelete(worker.id),
				refresh,
				summary: m.workers_delete_worker_summary({ worker: worker.name }),
				fallback: deleteFailed
			});
		}, deleteFailed);

		const report = outcome.report;
		if (!report) return;
		if (report.error) {
			deletion.setError(deleteFailed);
			return;
		}
		deleted = true;
		alertOpen = false;
		onReport(report);
	}

	/** The dialog's own trigger unmounts with the record: hand focus back to the table. */
	function focusAfterClose(event: Event) {
		if (!deleted) return;
		event.preventDefault();
		onAfterDelete?.();
	}
</script>

<div class="border-t border-rule pt-4">
	<Button
		type="button"
		variant="destructive"
		tapTarget="wideCompact"
		onclick={() => {
			deletion.clearError();
			alertOpen = true;
		}}
	>
		{m.workers_delete_worker_action()}
	</Button>
</div>

<DeleteConfirmDialog
	bind:open={alertOpen}
	subject={worker.name}
	pending={deletion.pending}
	errorMessage={deletion.errorMessage}
	onConfirm={confirmDelete}
	onCloseAutoFocus={focusAfterClose}
>
	{m.workers_delete_worker_body({ worker: worker.name })}
</DeleteConfirmDialog>
