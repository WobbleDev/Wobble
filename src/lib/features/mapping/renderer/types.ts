import type { Assessment, LabelAlign } from '../solver/types.ts';

export type ThemeMode = 'light' | 'dark';

export interface ViewportSize {
	cssWidth: number;
	cssHeight: number;
	dpr: number;
}

export interface MapInsets {
	left: number;
	right: number;
	top: number;
	bottom: number;
}

export interface MapRenderState {
	theme: ThemeMode;
	hoveredNodeId: string | null;
	selectedNodeId: string | null;
	isolatedNodeId: string | null;
	ghostedNodeIds: ReadonlySet<string>;
	hiddenNodeIds: ReadonlySet<string>;
	hiddenEdgeSet?: ReadonlySet<string>;
	cuedEdgeKeys?: ReadonlySet<string>;
	highlightedNodeIds: ReadonlySet<string> | null;
	searchMatchIds: ReadonlySet<string> | null;
	focusedNodeId?: string | null;
	primaryLabels?: ReadonlyMap<string, string>;
	secondaryLabels?: ReadonlyMap<string, string>;
	unconnectedLabel?: string;
	colorForAssessment?: (assessment: Assessment) => string;
	insets?: Partial<MapInsets>;
}

export interface RenderedWorkerLabel {
	nodeId: string;
	text: string;
	x: number;
	y: number;
	align: LabelAlign;
	box: [number, number, number, number];
	alpha: number;
	isFocused: boolean;
}

export interface RenderedHullHeading {
	hullId: string;
	text: string;
	countText: string;
	depth: number;
	isIsolateShelf: boolean;
	x: number;
	y: number;
	box: [number, number, number, number];
	alpha: number;
}

export interface RenderedLabels {
	workers: readonly RenderedWorkerLabel[];
	hulls: readonly RenderedHullHeading[];
}
