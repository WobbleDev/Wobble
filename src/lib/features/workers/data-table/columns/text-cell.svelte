<script lang="ts">
	/** A text Attribute in the Workers table: one line, cut with "…". Edited in the record panel. */
	let { text, emptyLabel }: { text: string; emptyLabel: string } = $props();
</script>

<span class={['block truncate', !text && 'text-ink-3']} title={text || undefined}>
	{text || emptyLabel}
</span>
