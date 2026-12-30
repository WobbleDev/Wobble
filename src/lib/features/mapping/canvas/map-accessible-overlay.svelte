<script lang="ts">
	/**
	 * Transparent HTML overlay positioned over the Canvas 2D map surface.
	 * Provides keyboard navigation, focus management, and screen-reader worker names
	 * without blocking canvas pan/zoom or inflating DOM size on large worksites.
	 */
	import { SvelteMap, SvelteSet } from 'svelte/reactivity';
	import type { AssessmentOption } from '#lib/domain-vocabulary.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { RenderedLabels, ViewportSize } from '../renderer/types.ts';
	import { wobbleRegionLabelKey } from '../solver/network-graph.ts';
	import { dotScale, screenRadius } from '../solver/route-audit.ts';
	import type {
		Assessment,
		CameraState,
		HullContour,
		LayoutScene,
		PositionedNode
	} from '../solver/types.ts';

	const MAX_FULL_DOM_NODES = 600;
	const LARGE_MAP_HUB_LIMIT = 60;

	const assessmentToOption: Record<Assessment, AssessmentOption> = {
		leader: 'Leader',
		activist: 'Activist',
		supporter: 'Supporter',
		disengaged: 'Disengaged',
		hostile: 'Hostile',
		unassessed: 'Unassessed'
	};

	type Props = {
		scene: LayoutScene;
		hiddenIds: ReadonlySet<string>;
		fadedIds: ReadonlySet<string>;
		ghostedIds?: ReadonlySet<string>;
		renderedLabels?: RenderedLabels;
		hulls?: readonly HullContour[];
		selectedId: string;
		focusedId: string;
		tooltipId?: string;
		camera: CameraState;
		viewport: ViewportSize;
		isInteracting: boolean;
		shouldSuppressClick: () => boolean;
		onSelect: (id: string) => void;
		onFocusNode: (id: string) => void;
		onBlurNode: (id: string) => void;
		onHover: (id: string) => void;
		onEscape: () => void;
	};

	let {
		scene,
		hiddenIds,
		fadedIds,
		ghostedIds,
		renderedLabels,
		hulls,
		selectedId,
		focusedId,
		tooltipId,
		camera,
		viewport,
		isInteracting,
		shouldSuppressClick,
		onSelect,
		onFocusNode,
		onBlurNode,
		onHover,
		onEscape
	}: Props = $props();

	const visibleNodes = $derived(scene.nodes.filter((node) => !hiddenIds.has(node.id)));
	// Keep each button inside its painted dot. The canvas picks the nearest worker
	// in the surrounding touch area, so nearby buttons cannot steal a dense hub's click.
	const markScale = $derived(dotScale(scene, camera.zoom));

	const renderedNodes = $derived.by(() => {
		if (visibleNodes.length <= MAX_FULL_DOM_NODES) return visibleNodes;

		const result: PositionedNode[] = [];
		const seen = new SvelteSet<string>();
		const add = (node: PositionedNode) => {
			if (seen.has(node.id)) return;
			seen.add(node.id);
			result.push(node);
		};

		if (selectedId) {
			const selected = visibleNodes.find((node) => node.id === selectedId);
			if (selected) add(selected);
		}
		if (focusedId && focusedId !== selectedId) {
			const focused = visibleNodes.find((node) => node.id === focusedId);
			if (focused) add(focused);
		}

		const byDegree = [...visibleNodes].sort(
			(a, b) => b.degree - a.degree || a.id.localeCompare(b.id)
		);
		let hubsAdded = 0;
		for (const node of byDegree) {
			if (hubsAdded >= LARGE_MAP_HUB_LIMIT) break;
			if (seen.has(node.id)) continue;
			add(node);
			hubsAdded += 1;
		}
		return result;
	});

	const hullById = $derived(new SvelteMap((hulls ?? []).map((hull) => [hull.id, hull])));

	const regionLabelSpans = $derived.by(() => {
		if (!renderedLabels || renderedLabels.hulls.length === 0) return [];
		const out: Array<{
			hullId: string;
			regionKey: string;
			depth: number;
			text: string;
			countText: string;
			anchorX: string;
			anchorY: string;
			box: readonly [number, number, number, number];
		}> = [];
		for (const renderedHull of renderedLabels.hulls) {
			const hull = hullById.get(renderedHull.hullId);
			if (!hull || hull.is_isolate_shelf || hull.is_community) continue;
			let regionKey: string;
			if (hull.depth === 0) {
				regionKey = wobbleRegionLabelKey(hull.attribute_value);
			} else if (hull.depth === 1 && hull.parent_id !== null) {
				const encodedParent = hull.parent_id.replace(/^L0:/, '');
				regionKey = wobbleRegionLabelKey(encodedParent, hull.attribute_value);
			} else {
				continue;
			}
			out.push({
				hullId: renderedHull.hullId,
				regionKey,
				depth: hull.depth,
				text: renderedHull.text,
				countText: renderedHull.countText,
				anchorX: hull.label_anchor[0].toFixed(3),
				anchorY: hull.label_anchor[1].toFixed(3),
				box: renderedHull.box
			});
		}
		return out;
	});

	const workerLabelSpans = $derived.by(() => {
		if (!renderedLabels || renderedLabels.workers.length === 0) return [];
		if (visibleNodes.length > MAX_FULL_DOM_NODES) return [];
		return renderedLabels.workers.filter((lbl) => !hiddenIds.has(lbl.nodeId));
	});

	function worldBoxToScreen(box: readonly [number, number, number, number]): {
		left: number;
		top: number;
		width: number;
		height: number;
	} {
		return {
			left: viewport.cssWidth / 2 + (box[0] - camera.x) * camera.zoom,
			top: viewport.cssHeight / 2 + (box[1] - camera.y) * camera.zoom,
			width: Math.max(0, (box[2] - box[0]) * camera.zoom),
			height: Math.max(0, (box[3] - box[1]) * camera.zoom)
		};
	}

	function nodeAriaLabel(node: PositionedNode): string {
		const params = {
			name: node.name,
			assessment: assessmentLabel(assessmentToOption[node.assessment]),
			count: node.degree
		};
		return node.degree === 1 ? m.mapping_node_one(params) : m.mapping_node_other(params);
	}

	function screenPosition(node: PositionedNode): { sx: number; sy: number } {
		return {
			sx: viewport.cssWidth / 2 + (node.x - camera.x) * camera.zoom,
			sy: viewport.cssHeight / 2 + (node.y - camera.y) * camera.zoom
		};
	}

	function handleClick(event: MouseEvent, id: string) {
		if (shouldSuppressClick()) return;
		event.stopPropagation();
		onSelect(id);
	}

	function handleKeydown(event: KeyboardEvent, id: string) {
		if (event.key === 'Escape') {
			event.preventDefault();
			event.stopPropagation();
			onEscape();
		} else if (event.key === 'Enter' || event.key === ' ') {
			event.preventDefault();
			event.stopPropagation();
			if (!event.repeat) onSelect(id);
		}
	}
</script>

<!-- The canvas owns motion. Even a reduced-motion CSS transition can lag its frame. -->
<div class="pointer-events-none absolute inset-0 overflow-hidden *:transition-none">
	{#each renderedNodes as node (node.id)}
		{@const { sx, sy } = screenPosition(node)}
		{@const diameter = 2 * screenRadius(node, camera.zoom, markScale)}
		<button
			type="button"
			data-node-id={node.id}
			data-world-x={node.x.toFixed(3)}
			data-world-y={node.y.toFixed(3)}
			data-faded={fadedIds.has(node.id) ? 'true' : undefined}
			data-ghosted={ghostedIds?.has(node.id) ? 'true' : undefined}
			aria-pressed={node.id === selectedId}
			aria-label={nodeAriaLabel(node)}
			aria-describedby={focusedId === node.id ? tooltipId : undefined}
			class={[
				isInteracting ? 'pointer-events-none' : 'pointer-events-auto',
				'absolute top-0 left-0 cursor-pointer rounded-full border-0 bg-transparent p-0 focus:outline-none'
			]}
			style:width={`${diameter}px`}
			style:height={`${diameter}px`}
			style:transform={`translate3d(${sx}px, ${sy}px, 0) translate(-50%, -50%)`}
			onclick={(event) => handleClick(event, node.id)}
			onkeydown={(event) => handleKeydown(event, node.id)}
			onfocus={() => onFocusNode(node.id)}
			onblur={() => onBlurNode(node.id)}
			onpointerenter={() => onHover(node.id)}
			onpointerleave={() => onHover('')}
		></button>
	{/each}
	{#each regionLabelSpans as item (item.hullId)}
		{@const rect = worldBoxToScreen(item.box)}
		<span
			aria-hidden="true"
			data-region-label={item.regionKey}
			data-hull-depth={item.depth}
			data-anchor-x={item.anchorX}
			data-anchor-y={item.anchorY}
			style:font-size="11px"
			style:line-height="1"
			class="pointer-events-none absolute top-0 left-0 whitespace-nowrap text-transparent select-none"
			style:transform={`translate3d(${rect.left}px, ${rect.top}px, 0)`}
			style:width={`${rect.width}px`}
			style:height={`${rect.height}px`}
		>
			{item.text}{item.countText}
		</span>
	{/each}
	{#each workerLabelSpans as lbl (lbl.nodeId)}
		{@const rect = worldBoxToScreen(lbl.box)}
		<span
			aria-hidden="true"
			data-node-label={lbl.nodeId}
			style:font-size="11px"
			style:line-height="1"
			class="pointer-events-none absolute top-0 left-0 whitespace-nowrap text-transparent select-none"
			style:transform={`translate3d(${rect.left}px, ${rect.top}px, 0)`}
			style:width={`${rect.width}px`}
			style:height={`${rect.height}px`}
		>
			{lbl.text}
		</span>
	{/each}
</div>
