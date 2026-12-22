<script lang="ts">
	import ConfigurationEditor from '#lib/features/configuration/configuration-editor.svelte';
	import type { PageProps } from './$types';

	let { data }: PageProps = $props();
</script>

{#if data.worksite}
	<!-- A draft belongs to one Worksite: another one starts a new editor. -->
	{#key data.worksite.id}
		<ConfigurationEditor
			attributes={data.attributes}
			agitations={data.agitations}
			languages={data.languages}
			worksite={data.worksite}
			worksiteCount={data.worksites.length}
			workerCount={data.workers.length}
			workers={data.workers}
		/>
	{/key}
{/if}
