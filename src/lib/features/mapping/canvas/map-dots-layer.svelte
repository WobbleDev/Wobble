<script lang="ts">
	/**
	 * The map's dots: every Worker as a mark you can read, focus and drag, with its name
	 * and the leader that ties a displaced name to it.
	 */
	import { Circle } from 'layerchart';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { WorkerGraphNode } from '../engine/graph.ts';
	import { nameFontPx, type TextSnapshot } from '../engine/text.ts';
	import { mapLabelText } from '../labels/graph-label-placement.ts';
	import type { PlacedName } from '../labels/map-name-placement.ts';
	import { hitRadius, isHighlightFaded, nodeStroke, screenFixed } from '../map-style.ts';
	import type { MapViewModel } from '../map-view-model.ts';
	import type { createMapDrag } from './map-drag.svelte.ts';
	import { haloClipPathOf } from './map-drawing.ts';
	import type { createHoverIntent } from './map-hover-intent.svelte.ts';
	import type { createMapMotion } from './map-motion.svelte.ts';

	type Hover = ReturnType<typeof createHoverIntent>;
	type Props = {
		motion: ReturnType<typeof createMapMotion>;
		viewModel: MapViewModel;
		drag: ReturnType<typeof createMapDrag>;
		hover: Hover;
		/** The chart's tooltip, which a resting pointer opens. */
		tooltip: Parameters<Hover['leave']>[0];
		placements: ReadonlyMap<string, PlacedName>;
		textSnapshot: TextSnapshot | undefined;
		zoom: number;
		radiusFor: (node: WorkerGraphNode) => number;
		colorFor: (node: WorkerGraphNode) => string;
		previewId: string;
		onSelect: (workerId: string) => void;
		onKey: (event: KeyboardEvent, node: WorkerGraphNode) => void;
	};

	let {
		motion,
		viewModel,
		drag,
		hover,
		tooltip,
		placements,
		textSnapshot,
		zoom,
		radiusFor,
		colorFor,
		previewId,
		onSelect,
		onKey
	}: Props = $props();

	const haloClipId = $props.id();
	// Clip every halo around every painted dot, including its own. SVG clipping
	// affects hit testing, so a real pointer always reaches the painted dot's button.
	const haloClipPath = $derived(
		haloClipPathOf(
			viewModel.visibleNodes.map((node) => ({
				...(motion.drawn.get(node.id) ?? { x: 0, y: 0 }),
				radius: radiusFor(node),
				hit: hitRadius(radiusFor(node), zoom)
			}))
		)
	);

	/** Selecting a Worker by pointer: a drag that moved the dot is not a selection. */
	function selectNode(event: MouseEvent, node: WorkerGraphNode) {
		event.stopPropagation();
		if (drag.suppressesNodeClick()) return;
		onSelect(node.id);
	}
</script>

<!-- One button owns the halo and dot. The shared clip leaves every
                                 painted dot reachable above overlapping halos. -->
<defs>
	<clipPath id={haloClipId} clipPathUnits="userSpaceOnUse">
		<path d={haloClipPath} clip-rule="evenodd" />
	</clipPath>
</defs>

{#each motion.nodes as node (node.id)}
	{@const point = motion.drawn.get(node.id) ?? { x: 0, y: 0 }}
	{@const radius = radiusFor(node)}
	{@const labelPlacement = placements.get(node.id)}
	{@const isActive =
		viewModel.selectedId === node.id ||
		viewModel.hoveredId === node.id ||
		drag.draggedWorker?.id === node.id ||
		previewId === node.id}
	<g>
		<g
			class={[
				'outline-none focus-visible:[&>circle[data-focus-ring]]:stroke-ring',
				!motion.isolating && 'transition-opacity duration-(--motion-fast) ease-(--ease-out)'
			]}
			style:opacity={motion.nodeOpacity(node)}
			pointer-events={motion.isLeaving(node.id) ? 'none' : undefined}
			aria-hidden={motion.isLeaving(node.id) ? 'true' : undefined}
			role="button"
			tabindex={motion.isLeaving(node.id) ? -1 : 0}
			data-node-id={node.id}
			data-faded={isHighlightFaded(node.id, viewModel) ? 'true' : undefined}
			aria-pressed={viewModel.selectedId === node.id}
			aria-label={node.relationshipCount === 1
				? m.mapping_node_one({
						name: node.name,
						assessment: assessmentLabel(node.assessment),
						count: node.relationshipCount
					})
				: m.mapping_node_other({
						name: node.name,
						assessment: assessmentLabel(node.assessment),
						count: node.relationshipCount
					})}
			onclick={(event) => selectNode(event, node)}
			onkeydown={(event) => onKey(event, node)}
			onpointerenter={() => hover.enter(node)}
			onpointerleave={() => hover.leave(tooltip)}
			onpointermove={(event) => hover.move(event, node, tooltip)}
			onpointerup={(event) => hover.up(event, node, tooltip)}
			onpointerdown={(event) => {
				// Pressing a Worker puts the card away and arms the drag.
				hover.press(tooltip);
				drag.startWorker(event, node.id);
			}}
		>
			<circle
				cx={point.x}
				cy={point.y}
				r={hitRadius(radius, zoom)}
				fill="transparent"
				pointer-events={motion.isLeaving(node.id) ? 'none' : 'all'}
				data-hit-for={node.id}
				clip-path={`url(#${haloClipId})`}
			/>
			<!-- The focus ring leaves a gap between the mark and the boundary,
			     so a low-degree dot still shows where focus is. -->
			<circle
				cx={point.x}
				cy={point.y}
				r={radius + screenFixed(6, zoom)}
				class="fill-none stroke-transparent transition-colors duration-(--motion-fast) ease-(--ease-out)"
				class:stroke-ring={isActive}
				data-focus-ring
				pointer-events="none"
				stroke-width={drag.draggedWorker?.id === node.id ? 3.5 : 2.5}
				vector-effect="non-scaling-stroke"
			/>
			<Circle
				cx={point.x}
				cy={point.y}
				r={radius}
				fill={colorFor(node)}
				class="stroke-2 transition-colors duration-(--motion-fast) ease-(--ease-out)"
				stroke={nodeStroke(node, colorFor)}
			/>
			{#if viewModel.selectedId === node.id}
				<circle
					cx={point.x}
					cy={point.y}
					r={radius + screenFixed(3, zoom)}
					fill="none"
					class="stroke-ink"
					stroke-width="2"
					vector-effect="non-scaling-stroke"
					pointer-events="none"
					data-selected-ring={node.id}
				/>
			{/if}
		</g>
		{#if labelPlacement?.leader}
			<!-- A short leader tells a displaced name its dot; it is thinner, dotted and
			     round-capped, so it never reads as a Relationship. -->
			<line
				x1={labelPlacement.leader.x1}
				y1={labelPlacement.leader.y1}
				x2={labelPlacement.leader.x2}
				y2={labelPlacement.leader.y2}
				class="stroke-ink-3"
				stroke-width="1"
				stroke-dasharray="1 2.5"
				stroke-linecap="round"
				vector-effect="non-scaling-stroke"
				style:opacity={motion.nameOpacity(node)}
				pointer-events="none"
				aria-hidden="true"
				data-name-leader={node.id}
			/>
		{/if}
		{#if labelPlacement}
			<!-- Keep the glyphs in screen pixels. Scaling the text around its anchor
			     avoids reshaping it (and stale browser metrics) on every zoom. -->
			<text
				transform={`translate(${labelPlacement.x} ${labelPlacement.y}) scale(${1 / zoom})`}
				text-anchor={labelPlacement.textAnchor}
				dominant-baseline="central"
				aria-hidden="true"
				data-node-label={node.id}
				data-name-metrics={textSnapshot?.names.has(node.id)
					? `${textSnapshot.names.get(node.id)?.width}x${textSnapshot.names.get(node.id)?.height}`
					: undefined}
				class={[
					'pointer-events-none fill-ink font-medium',
					!motion.isolating && 'transition-opacity duration-(--motion-fast) ease-(--ease-out)'
				]}
				style:opacity={motion.nameOpacity(node)}
				font-size={nameFontPx}
				paint-order="stroke"
				stroke="var(--panel)"
				stroke-width="3"
			>
				<title>{node.name}</title>
				{mapLabelText(node.name)}
			</text>
		{/if}
	</g>
{/each}
