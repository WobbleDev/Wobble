<script lang="ts">
	import { choiceAttributes } from '#lib/domain-vocabulary.ts';
	import { getActiveWorksite } from '#lib/shared/app/active-worksite.ts';
	import DataTable from '#lib/features/workers/data-table/data-table.svelte';
	import { columnsKey, createColumns } from '#lib/features/workers/data-table/columns/columns.ts';
	import { core } from '#lib/client/generated/core.ts';
	import type { Agitation, WorkerAttributeValues } from '#lib/domain-vocabulary.ts';
	import { page } from '$app/state';
	import { afterNavigate } from '$app/navigation';
	import { createFirstWorkerLink } from '#lib/shared/workers/first-worker-link.svelte.ts';
	import { replaceCurrentUrl } from '#lib/shared/app/navigation.ts';
	import { createWorkerEdits, setWorkerEdits } from '#lib/features/workers/worker-edits.ts';
	import { getEditModel } from '#lib/features/workers/edit-model.svelte.ts';
	import { personState } from '#lib/shared/workers/person-state.svelte.ts';
	import { parseWorkerFilters, toColumnFilters } from '#lib/shared/workers/worker-filters.ts';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
	const edits = getEditModel();
	const activeWorksite = getActiveWorksite();
	setWorkerEdits(
		createWorkerEdits({
			writeAssessment: (id, value) =>
				core.editWorker({ id, change: { kind: 'assessment', value } }).then((r) => r.edit),
			writeText: (id, field, value) =>
				core.editWorker({ id, change: { kind: 'text', field, value } }).then((r) => r.edit),
			writeBatch: (changes) => core.changeWorkers({ changes }).then((r) => r.edit),
			refresh: () => activeWorksite.refresh()
		})
	);

	// Consume the link after the table has mounted and can answer the request.
	afterNavigate(
		createFirstWorkerLink({
			replaceUrl: (edit) => replaceCurrentUrl(edit, page.state),
			emptyWorksite: () => !!data.worksite && data.workers.length === 0,
			requestNewWorker: () => edits.requestNewWorker()
		})
	);

	let columnsMemo: { key: string; columns: ReturnType<typeof createColumns> } | undefined;
	const columns = $derived.by(() => {
		const key = columnsKey(data.attributes, data.agitations, data.languages);
		if (columnsMemo?.key !== key) {
			columnsMemo = {
				key,
				columns: createColumns(data.attributes, data.agitations, data.languages)
			};
		}
		return columnsMemo.columns;
	});
	// The address names Attributes by id; parsing needs the Worksite vocabulary so a
	// condition that names a deleted Attribute is dropped rather than applied.
	const initialFilters = $derived(
		toColumnFilters(
			parseWorkerFilters(
				new URLSearchParams(page.url.search),
				choiceAttributes(data.attributes),
				data.agitations
			)
		)
	);
	const person = $derived(personState.forWorksite(data.worksite?.id));

	// A legacy link's q, sel and worker are ignored and stripped with the filter
	// normalization; the open record comes from private renderer memory or a user action.

	function deleteWorker(id: string) {
		return core.deleteWorker({ id }).then((r) => r.edit);
	}

	async function createAgitation(text: string): Promise<Agitation> {
		return (await core.addAgitation({ text })).value;
	}

	function createWorker(name: string, attributes: WorkerAttributeValues) {
		return core.createWorker({ name, attributes }).then(({ value, edit }) => ({
			worker: value,
			edit
		}));
	}
</script>

<div class="flex h-full min-h-0 min-w-0 flex-col">
	<DataTable
		data={data.workers}
		{columns}
		attributes={data.attributes}
		agitations={data.agitations}
		languages={data.languages}
		{initialFilters}
		{person}
		onUpdateAttribute={(id, attributeId, value) =>
			core
				.editWorker({ id, change: { kind: 'attribute', attributeId, value } })
				.then((r) => r.edit)}
		onUpdateLanguages={(id, value) =>
			core.editWorker({ id, change: { kind: 'languages', value } }).then((r) => r.edit)}
		onAddNote={(id, note) =>
			core.editWorker({ id, change: { kind: 'addNote', text: note.text } }).then((r) => r.edit)}
		onDeleteNote={(id, noteId) =>
			core.editWorker({ id, change: { kind: 'deleteNote', noteId } }).then((r) => r.edit)}
		onEditNote={(id, edit) =>
			core
				.editWorker({ id, change: { kind: 'editNote', noteId: edit.id, text: edit.text } })
				.then((r) => r.edit)}
		onAddRelationship={(id, otherWorkerId) =>
			core
				.editWorker({ id, change: { kind: 'addRelationship', otherWorkerId } })
				.then((r) => r.edit)}
		onRemoveRelationship={(id, otherWorkerId) =>
			core
				.editWorker({ id, change: { kind: 'removeRelationship', otherWorkerId } })
				.then((r) => r.edit)}
		onAssignAgitation={(id, agitationId) =>
			core.editWorker({ id, change: { kind: 'assignAgitation', agitationId } }).then((r) => r.edit)}
		onUnassignAgitation={(id, agitationId) =>
			core
				.editWorker({ id, change: { kind: 'unassignAgitation', agitationId } })
				.then((r) => r.edit)}
		onCreateAgitation={createAgitation}
		onCreateWorker={createWorker}
		onDeleteWorker={deleteWorker}
		onRefresh={() => activeWorksite.refresh()}
	/>
</div>
