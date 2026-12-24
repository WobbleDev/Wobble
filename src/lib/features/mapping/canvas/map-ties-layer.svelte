<script lang="ts">
	/**
	 * The map's ties: one path for each Relationship drawn, along its final route once the
	 * dots have landed and straight between them while they move.
	 */
	import { canonicalPairKey } from '#lib/shared/workers/recent-relationship.svelte.ts';
	import { smallNetworkLimit } from '../engine/types.ts';
	import type { applyManual } from '../layout/graph-manual.ts';
	import { isEgoLink } from '../map-style.ts';
	import type { MapViewModel } from '../map-view-model.ts';
	import type { createMapMotion } from './map-motion.svelte.ts';

	type Settled = ReturnType<typeof applyManual>;
	type Props = {
		motion: ReturnType<typeof createMapMotion>;
		viewModel: MapViewModel;
		/** The final paths, while they draw. */
		routes: Settled['routes'];
		crossLinkIds: Settled['crossLinkIds'];
		grouped: boolean;
		/** The Worker under the pointer in a drag. */
		draggedId: string | undefined;
		previewId: string;
		/** The pairs whose new Relationship is being pointed out. */
		activeCueKeys: ReadonlySet<string>;
		reducedMotion: boolean;
	};

	let {
		motion,
		viewModel,
		routes,
		crossLinkIds,
		grouped,
		draggedId,
		previewId,
		activeCueKeys,
		reducedMotion
	}: Props = $props();
</script>

{#each motion.links as link (link.id)}
	{@const sourceId = link.source}
	{@const targetId = link.target}
	{@const dragging = draggedId === sourceId || draggedId === targetId}
	{@const previewing =
		previewId && (sourceId === previewId || targetId === previewId) && isEgoLink(link, viewModel)}
	{@const sourcePoint = motion.drawn.get(sourceId) ?? { x: 0, y: 0 }}
	{@const targetPoint = motion.drawn.get(targetId) ?? { x: 0, y: 0 }}
	{@const isCross = !viewModel.isolated && crossLinkIds.has(link.id)}
	{@const isCued = activeCueKeys.has(canonicalPairKey(sourceId, targetId))}
	{@const path =
		routes?.get(link.id)?.d ??
		`M ${sourcePoint.x} ${sourcePoint.y} L ${targetPoint.x} ${targetPoint.y}`}
	<!-- A tie that crosses between groups is drawn heavier, so the
	     bridges between groups stand out from the ties inside them. -->
	<path
		d={path}
		class={dragging || isEgoLink(link, viewModel) || isCued ? 'stroke-ink' : 'stroke-ink-3'}
		fill="none"
		stroke-width={(previewing || dragging
			? 2.5
			: isCross
				? 2
				: !grouped && viewModel.layoutNodes.length <= smallNetworkLimit
					? 1.5
					: 1) + (isCued ? 1.5 : 0)}
		style:stroke-opacity={isCued
			? 1
			: (dragging ? 0.9 : motion.linkOpacity(link)) * motion.revealOpacity}
		style:transition={reducedMotion || motion.isolating
			? 'none'
			: isCued
				? 'stroke-opacity var(--motion-travel) var(--ease-out), stroke-width var(--motion-travel) var(--ease-out)'
				: 'stroke-opacity var(--motion-base) var(--ease-out), stroke-width var(--motion-fast) var(--ease-out), opacity var(--motion-slow) var(--ease-out)'}
		vector-effect="non-scaling-stroke"
		data-tie={isCross ? 'cross' : 'within'}
		data-tie-id={link.id}
		data-tie-source={sourceId}
		data-tie-target={targetId}
		data-tie-cued={isCued ? 'true' : undefined}
		pointer-events="none"
	/>
{/each}

<style>
	@starting-style {
		path[data-tie-id] {
			opacity: 0;
		}
	}
</style>
