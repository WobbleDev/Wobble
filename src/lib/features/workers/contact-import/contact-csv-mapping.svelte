<script lang="ts">
	import { choiceAttributes } from '#lib/domain-vocabulary.ts';
	import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { m } from '#lib/paraglide/messages.js';
	import CsvColumnSelect from './csv-column-select.svelte';
	import type { ContactCsvColumns } from './csv-import-utils.ts';

	type Props = {
		fileName: string;
		worksiteName: string;
		headers: readonly string[];
		columns: ContactCsvColumns;
		samples: (role: keyof ContactCsvColumns) => string[];
		onColumn: (role: keyof ContactCsvColumns, index: number) => void;
		attributes: readonly WorkerAttributeDefinition[];
		attributeColumns: Readonly<Record<string, number>>;
		attributeSamples: (attributeId: string) => string[];
		onAttributeColumn: (attributeId: string, index: number) => void;
		mappedCount: number;
		headingEl?: HTMLHeadingElement | null;
	};

	let {
		fileName,
		worksiteName,
		headers,
		columns,
		samples,
		onColumn,
		attributes,
		attributeColumns,
		attributeSamples,
		onAttributeColumn,
		mappedCount,
		headingEl = $bindable(null)
	}: Props = $props();

	const mappedSummary = $derived(
		headers.length === 1
			? m.workers_import_columns_mapped_one({ mapped: mappedCount })
			: m.workers_import_columns_mapped_many({ mapped: mappedCount, total: headers.length })
	);
</script>

<div class="grid min-w-0 gap-4">
	<div class="grid gap-1">
		<h2
			bind:this={headingEl}
			tabindex="-1"
			class="text-base font-medium outline-none focus-visible:rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
		>
			{m.workers_import_step_mapping()}
		</h2>
		<p class="truncate text-sm font-medium" title={fileName}>{fileName}</p>
		<p class="text-sm text-muted-foreground">
			{m.workers_import_worksite({ worksite: worksiteName })}
		</p>
	</div>

	<div class="flex flex-wrap items-baseline justify-between gap-2">
		<p class="text-sm text-muted-foreground">{m.workers_import_columns_hint()}</p>
		<p class="text-xs font-medium text-muted-foreground tabular-nums">{mappedSummary}</p>
	</div>

	<div class="grid grid-cols-1 gap-4 sm:grid-cols-3">
		<CsvColumnSelect
			label={m.workers_import_name_required()}
			{headers}
			placeholder={m.workers_import_select_column()}
			samples={samples('name')}
			bind:selected={() => columns.name, (index) => onColumn('name', index)}
		/>
		<CsvColumnSelect
			label={m.workers_import_phone_optional()}
			{headers}
			placeholder={m.workers_import_do_not_import()}
			samples={samples('phone')}
			bind:selected={() => columns.phone, (index) => onColumn('phone', index)}
		/>
		<CsvColumnSelect
			label={m.workers_import_email_optional()}
			{headers}
			placeholder={m.workers_import_do_not_import()}
			samples={samples('email')}
			bind:selected={() => columns.email, (index) => onColumn('email', index)}
		/>
	</div>

	{#if choiceAttributes(attributes).length > 0}
		<div
			role="group"
			aria-label={m.workers_import_attributes_group()}
			class="grid grid-cols-1 gap-4 sm:grid-cols-3"
		>
			{#each choiceAttributes(attributes) as attribute (attribute.id)}
				<CsvColumnSelect
					label={attribute.name}
					{headers}
					placeholder={m.workers_import_do_not_import()}
					samples={attributeSamples(attribute.id)}
					bind:selected={
						() => attributeColumns[attribute.id] ?? -1,
						(index) => onAttributeColumn(attribute.id, index)
					}
				/>
			{/each}
		</div>
	{/if}
</div>
