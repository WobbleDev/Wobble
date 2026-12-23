import { describe, expect, it, vi } from 'vitest';
import { worker } from '#lib/testing/builders.ts';
import { createBullseyeNavigation } from './bullseye-navigation.svelte.ts';

function setup(count = 3) {
	const focused: number[] = [];
	const dot = worker({ assessment: 'Leader' });
	const host = {
		dotCount: () => count,
		dotElements: Array.from(
			{ length: count },
			(_, index) => ({ focus: () => void focused.push(index) }) as SVGCircleElement
		),
		onhide: vi.fn(),
		ontoggle: vi.fn()
	};
	const navigation = createBullseyeNavigation(host);

	function press(key: string) {
		const preventDefault = vi.fn();
		const event = { key, preventDefault } as unknown as KeyboardEvent;
		navigation.handleDotKeydown(event, navigation.activeDotIndex, dot);
		return preventDefault;
	}

	return { navigation, host, dot, focused, press };
}

describe('createBullseyeNavigation', () => {
	it('steps in chart order and focuses the same dot again at either end', () => {
		const { navigation, focused, press } = setup();
		expect(navigation.activeDotIndex).toBe(0);
		for (const [key, index] of [
			['ArrowLeft', 0],
			['ArrowRight', 1],
			['ArrowDown', 2],
			['ArrowRight', 2],
			['ArrowUp', 1],
			['ArrowLeft', 0]
		] as const) {
			expect(press(key)).toHaveBeenCalledOnce();
			expect(navigation.activeDotIndex).toBe(index);
		}
		expect(focused).toEqual([0, 1, 2, 2, 1, 0]);
	});

	it('uses the current plotted count for End and returns to the first dot with Home', () => {
		const { navigation, host, focused, press } = setup();
		host.dotCount = () => 2;
		expect(press('End')).toHaveBeenCalledOnce();
		expect(navigation.activeDotIndex).toBe(1);
		expect(press('Home')).toHaveBeenCalledOnce();
		expect(navigation.activeDotIndex).toBe(0);
		expect(focused).toEqual([1, 0]);
	});

	it.each(['Enter', ' '])('toggles the focused worker and circle on %j', (key) => {
		const { navigation, host, dot, focused, press } = setup();
		navigation.activeDotIndex = 1;
		expect(press(key)).toHaveBeenCalledOnce();
		expect(host.ontoggle).toHaveBeenCalledExactlyOnceWith(dot, host.dotElements[1]);
		expect(navigation.activeDotIndex).toBe(1);
		expect(focused).toEqual([]);
	});

	it('hides on Escape without consuming it and leaves zoom keys to the chart', () => {
		const { host, focused, press } = setup();
		expect(press('Escape')).not.toHaveBeenCalled();
		expect(host.onhide).toHaveBeenCalledOnce();
		expect(press('=')).not.toHaveBeenCalled();
		expect(host.ontoggle).not.toHaveBeenCalled();
		expect(focused).toEqual([]);
	});

	it('has no circle to toggle or focus on an empty chart', () => {
		const { navigation, host, focused, press } = setup(0);
		expect(press('Enter')).toHaveBeenCalledOnce();
		expect(host.ontoggle).not.toHaveBeenCalled();
		expect(press('ArrowRight')).toHaveBeenCalledOnce();
		expect(navigation.activeDotIndex).toBe(-1);
		expect(focused).toEqual([]);
	});
});
