import { labDotSizeKeyGeometry, type DotKeyStep } from './renderer/dot-size-key-lab.ts';
import type { LayoutScene } from './solver/types.ts';

export type { DotKeyStep };

/**
 * Computes the dot-size key circles matching the lab renderer's `dotScale` and
 * `screenRadius` for 0 through 5+ relationships.
 */
export function dotSizeKeyGeometry(
	scene?: LayoutScene,
	zoom?: number
): {
	steps: DotKeyStep[];
	width: number;
	height: number;
} {
	return labDotSizeKeyGeometry(scene, zoom);
}
