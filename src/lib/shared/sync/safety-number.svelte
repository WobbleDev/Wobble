<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/** Show the two groups exactly as the core supplied them, including leading zeroes. */
	let { value }: { value: string } = $props();
</script>

<output
	class="inline-block w-fit max-w-full rounded-control border border-rule bg-panel px-3 py-1 font-mono text-xl font-semibold tracking-[0.12em] whitespace-normal text-ink tabular-nums sm:text-2xl"
	aria-label={m.sync_safety_number()}
	data-safety-number
>
	{value}
</output>
