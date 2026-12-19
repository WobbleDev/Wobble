<script lang="ts">
	import { MediaQuery } from 'svelte/reactivity';
	let { kind, value }: { kind: 'theme' | 'density'; value: string } = $props();
	const dark = new MediaQuery('(prefers-color-scheme: dark)');
	const theme = $derived(value === 'system' ? (dark.current ? 'dark' : 'light') : value);
</script>

<!-- Anonymous rows use the same surface colors and density scale as the roster. -->
<span
	aria-hidden="true"
	class="sample"
	data-preview-theme={kind === 'theme' ? theme : undefined}
	data-preview-density={kind === 'density' ? value : undefined}
>
	{#if kind === 'theme'}
		<span class="rail"><i></i><i></i><i></i></span>
	{/if}
	<span class="paper">
		{#each [62, 80, 48, 74] as length (length)}
			<span class="row">
				<i style:width="{length}%"></i>
				<span><i></i><i></i></span>
			</span>
		{/each}
	</span>
</span>

<style>
	.sample {
		display: flex;
		width: 100%;
		height: 5.25rem;
		overflow: hidden;
		border: 1px solid var(--rule);
		background: var(--page);
		gap: 7%;
		padding: 0.45rem;
		border-radius: calc(var(--radius-control) - 1px);
		margin-bottom: 0.35rem;
	}
	.paper,
	.rail {
		background: var(--panel);
		border-radius: 0.15rem;
		box-shadow: 0 0.5px 2px color-mix(in srgb, var(--ink) 16%, transparent);
	}
	.rail {
		width: 22%;
		background: var(--nav);
		padding-top: 0.75rem;
	}
	.rail i {
		width: 65%;
		margin: 0.4rem auto;
	}
	.rail i:nth-child(2) {
		opacity: 0.85;
	}
	.paper {
		flex: 1;
		min-width: 0;
		align-self: center;
	}
	.row {
		display: grid;
		height: 1rem;
		grid-template-columns: 56% 44%;
		align-items: center;
		padding-inline: 6%;
	}
	.row + .row {
		border-top: 1px solid var(--rule);
	}
	i {
		display: block;
		border-radius: 2px;
		height: 0.2rem;
		background: var(--ink);
		opacity: 0.44;
	}
	.row span {
		display: flex;
		align-items: center;
		gap: 10%;
	}
	.row span i:first-child {
		background: var(--assess-leader);
		width: 0.35rem;
		height: 0.35rem;
		opacity: 1;
		border-radius: 100%;
	}
	.row:nth-child(2) span i:first-child {
		background: var(--assess-supporter);
	}
	.row:nth-child(3) span i:first-child {
		background: var(--assess-activist);
	}
	.row:nth-child(4) span i:first-child {
		background: var(--assess-disengaged);
	}
	.row span i + i {
		width: 54%;
		opacity: 0.28;
	}
	[data-preview-density] .row {
		height: calc(var(--row-h) * var(--density-scale) * 0.375);
	}
	[data-preview-density] i {
		height: calc(0.23rem * var(--density-scale));
	}
	@media (width<40rem) {
		.sample {
			margin: 0;
			width: 6rem;
			height: 3.5rem;
			grid-row: span 2;
			padding: 0.25rem;
		}
		.row {
			height: 0.7rem;
		}
		[data-preview-density] .row {
			height: calc(var(--row-h) * var(--density-scale) * 0.25);
		}
		.rail {
			display: none;
		}
	}
</style>
