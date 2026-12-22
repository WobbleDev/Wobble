/**
 * The map's scene: everything the drawing needs that does not depend on the camera, on a dot
 * being dragged, or on the page. The same input always gives the same scene.
 *
 * The page asks in two steps, because only it can measure text: `sceneText` says which strings
 * to measure, and `prepare` takes their sizes with the rest of the input.
 */
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import type { CompositionInput } from '../composition/graph-composition.ts';
import {
	createArranger,
	type ArrangeInput,
	type Arrangement
} from '../layout/graph-arrangement.ts';
import type { WorkerGraphLink, WorkerGraphNode } from './graph.ts';
import { settledFrameOf } from './settled-frame.ts';
import type { TextSnapshot } from './text.ts';
import { textStringsOf } from './text-strings.ts';
import type { MapLayoutMode, NoAnswerWords } from './types.ts';

type Size = { width: number; height: number };
type Rect = Size & { x: number; y: number };

export type SceneInput = {
	mode: MapLayoutMode;
	/** Everyone the layout places, and their Relationships. */
	nodes: readonly WorkerGraphNode[];
	links: readonly WorkerGraphLink[];
	groupingAttribute: WorkerAttributeDefinition | undefined;
	subGroupingAttribute: WorkerAttributeDefinition | undefined;
	/** How a group of Workers with no answer is headed. The page passes it in its own language. */
	noAnswer: NoAnswerWords;
	/** The user-set gap between group bodies. */
	gap: number;
	/** The canvas as laid out, what the page's controls leave free, and the keys floating in it. */
	canvas: Size;
	free: Size;
	reserved: readonly Rect[];
	/** Whose names stand at rest, in priority order. */
	restingNameIds: ReadonlySet<string>;
	/** Sizes of the strings `sceneText` listed. Without them a Grouped map is not composed. */
	text: TextSnapshot | undefined;
};

export type Scene = {
	/** Changes exactly when the automatic layout or its text does. Moving a dot never changes it. */
	revision: string;
	/** What the layout was asked, for the headings the page places again at each camera. */
	request: ArrangeInput;
	/** Positions, regions, Relationship paths, and the composition's names, headings and conflicts. */
	arrangement: Arrangement;
	/**
	 * `full`: names, headings and paths were chosen with the positions. `bare`: the solve ran out
	 * of allowance and kept the plain arrangement. `none`: this layout is not composed.
	 */
	composed: 'none' | 'bare' | 'full';
};

const composes = (input: Pick<SceneInput, 'mode' | 'groupingAttribute'>) =>
	input.mode === 'grouped' && input.groupingAttribute !== undefined;

/** The strings a scene reserves room for, and a key that changes when any of them does. */
export function sceneText(
	input: Pick<
		SceneInput,
		'mode' | 'nodes' | 'groupingAttribute' | 'subGroupingAttribute' | 'noAnswer' | 'restingNameIds'
	>
) {
	return textStringsOf({
		layoutNodes: input.nodes,
		restingLabelIds: input.restingNameIds,
		composes: composes(input),
		groupingAttribute: input.groupingAttribute,
		subGroupingAttribute: input.subGroupingAttribute,
		noAnswer: input.noAnswer
	});
}

/** One per mounted map: it keeps that map's layout cache. */
export function createSceneEngine() {
	const arrange = createArranger();

	return {
		prepare(input: SceneInput): Scene {
			const { mode, nodes, links, groupingAttribute, subGroupingAttribute, canvas, gap } = input;
			const composition: CompositionInput | undefined =
				composes(input) && input.text && input.free.width > 0
					? {
							freeCanvas: input.free,
							reserved: input.reserved,
							restingNameIds: [...input.restingNameIds].filter((id) =>
								nodes.some((node) => node.id === id)
							),
							text: input.text
						}
					: undefined;
			const request: ArrangeInput = {
				mode,
				nodes,
				links,
				groupingAttribute,
				subGroupingAttribute,
				noAnswer: input.noAnswer,
				canvas,
				gap,
				composition
			};
			const arrangement = arrange(request);
			return {
				revision: `${arrangement.revision}|${sceneText(input).key}`,
				request,
				arrangement,
				composed: !arrangement.composition
					? 'none'
					: arrangement.composition.headings.size > 0
						? 'full'
						: 'bare'
			};
		},
		/** For `labelViewRegions`, which places headings again at a camera. */
		arrange,
		/** How many layouts have been solved, for the tests that count them. */
		get solves() {
			return arrange.solves;
		}
	};
}

/** The part of a scene the camera frames: the visible Workers, with the regions around them. */
export function sceneFrame(input: {
	/** The scene's arrangement, with any manual moves applied. */
	arrangement: Pick<Arrangement, 'positions' | 'regions' | 'composition'>;
	composed: Scene['composed'];
	grouped: boolean;
	visibleNodes: readonly WorkerGraphNode[];
	radiusFor: (node: WorkerGraphNode) => number;
	labelGap: number;
}): Rect | undefined {
	return settledFrameOf({
		visibleNodes: input.visibleNodes,
		positions: input.arrangement.positions,
		baseRadiusFor: input.radiusFor,
		labelGap: input.labelGap,
		grouped: input.grouped,
		composedFrame: input.composed === 'full' ? input.arrangement.composition?.frame : undefined,
		regions: input.arrangement.regions
	});
}
