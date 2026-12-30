<script lang="ts">
	import { MediaQuery } from 'svelte/reactivity';
	import { m } from '#lib/paraglide/messages.js';
	let {
		kind,
		value = ''
	}: {
		kind: 'theme' | 'density' | 'contrast' | 'text-size' | 'window';
		value?: string;
	} = $props();
	const dark = new MediaQuery('(prefers-color-scheme: dark)');
	const theme = $derived(value === 'system' ? (dark.current ? 'dark' : 'light') : value);
</script>

{#if kind === 'contrast'}
	<span
		aria-hidden="true"
		data-preview-contrast
		class="inline-grid min-w-36 gap-2 rounded-control border border-rule-strong bg-panel p-3 text-left text-sm leading-tight text-ink select-none"
	>
		<span class="font-medium text-ink">{m.settings_sample_worker()}</span>
		<span class="text-ink-2">{m.settings_sample_notes()}</span>
	</span>
{:else if kind === 'text-size'}
	<span
		aria-hidden="true"
		data-preview-text-size
		class="inline-block min-w-36 rounded-control border border-rule bg-inset p-3 text-left leading-snug wrap-anywhere text-ink select-none"
	>
		{m.settings_sample_worker_name()}
	</span>
{:else if kind === 'window'}
	<span aria-hidden="true" data-preview-window={value} class="window-sketch">
		<span class="window-frame" class:remembered={value === 'remembered'}></span>
	</span>
{:else}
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
{/if}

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
		border-radius: var(--radius-control);
		margin-bottom: 0.35rem;
	}
	.paper,
	.rail {
		background: var(--panel);
		border-radius: var(--radius-surface);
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
		width: 100%;
		height: 0.45rem;
		margin-block: 0.275rem;
		opacity: 1;
	}
	.paper {
		box-shadow:
			0 -1px var(--ink),
			0 0 0 0.5px var(--edge);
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
		border-radius: var(--radius-control);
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
		width: 0.1875rem;
		height: 0.45rem;
		opacity: 1;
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
	@container (width < 28rem) {
		.sample {
			margin: 0;
			width: min(6rem, 32%);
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
	@container (width < 18rem) {
		.sample {
			width: 100%;
			grid-row: auto;
			grid-column: 1 / -1;
		}
	}
	.window-sketch {
		position: relative;
		display: inline-block;
		width: 4rem;
		height: 2.5rem;
		flex-shrink: 0;
		border: 1px solid var(--rule);
		border-radius: var(--radius-sm);
		background: var(--inset);
	}
	.window-frame {
		position: absolute;
		inset: 0.45rem 0.9rem;
		border: 1.5px solid var(--rule-strong);
		border-radius: var(--radius-control);
		background: var(--panel);
	}
	.window-frame.remembered {
		inset: 0.25rem 0.35rem 0.55rem 1.25rem;
		border-color: var(--ink);
	}
</style>
