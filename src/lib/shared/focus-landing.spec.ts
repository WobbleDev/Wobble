import { afterEach, describe, expect, it, vi } from 'vitest';
import { clearFocusLanding, markFocusLanding, resetFocusLandingForTest } from './focus-landing.ts';

function fakeElement(connected = true) {
	const attrs = new Map<string, string>();
	const listeners = new Map<string, Set<() => void>>();
	const el = {
		isConnected: connected,
		setAttribute(name: string, value: string) {
			attrs.set(name, value);
		},
		removeAttribute(name: string) {
			attrs.delete(name);
		},
		hasAttribute(name: string) {
			return attrs.has(name);
		},
		addEventListener(name: string, fn: () => void) {
			if (!listeners.has(name)) listeners.set(name, new Set());
			listeners.get(name)!.add(fn);
		},
		removeEventListener(name: string, fn: () => void) {
			listeners.get(name)?.delete(fn);
		},
		emit(name: string) {
			for (const fn of [...(listeners.get(name) ?? [])]) fn();
		}
	};
	return el as unknown as HTMLElement & {
		hasAttribute: (name: string) => boolean;
		emit: (name: string) => void;
	};
}

describe('focus landing mark', () => {
	afterEach(() => {
		resetFocusLandingForTest();
		vi.useRealTimers();
	});

	it('marks a connected target on keyboard return and clears on blur', () => {
		const el = fakeElement();
		markFocusLanding(el, { keyboard: true });
		expect(el.hasAttribute('data-focus-landing')).toBe(true);

		el.emit('blur');
		expect(el.hasAttribute('data-focus-landing')).toBe(false);
	});

	it('skips pointer returns and disconnected elements', () => {
		const pointerEl = fakeElement();
		markFocusLanding(pointerEl, { keyboard: false });
		expect(pointerEl.hasAttribute('data-focus-landing')).toBe(false);

		const detached = fakeElement(false);
		markFocusLanding(detached, { keyboard: true });
		expect(detached.hasAttribute('data-focus-landing')).toBe(false);
	});

	it('clears the previous mark when a new target lands and clears via fallback timer', () => {
		vi.useFakeTimers();
		const first = fakeElement();
		const second = fakeElement();
		markFocusLanding(first, { keyboard: true, durationMs: 320 });
		markFocusLanding(second, { keyboard: true, durationMs: 320 });

		expect(first.hasAttribute('data-focus-landing')).toBe(false);
		expect(second.hasAttribute('data-focus-landing')).toBe(true);

		vi.advanceTimersByTime(400);
		expect(second.hasAttribute('data-focus-landing')).toBe(false);
	});

	it('removes the mark on animation cancel or explicit clear', () => {
		const el = fakeElement();
		markFocusLanding(el, { keyboard: true });
		el.emit('animationcancel');
		expect(el.hasAttribute('data-focus-landing')).toBe(false);

		markFocusLanding(el, { keyboard: true });
		clearFocusLanding();
		expect(el.hasAttribute('data-focus-landing')).toBe(false);
	});
});
