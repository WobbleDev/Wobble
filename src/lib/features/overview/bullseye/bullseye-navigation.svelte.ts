import type { Worker } from '#lib/domain-vocabulary.ts';

interface BullseyeNavigationHost {
	dotCount(): number;
	readonly dotElements: readonly (SVGCircleElement | undefined)[];
	onhide(): void;
	ontoggle(worker: Worker, element: SVGCircleElement): void;
}

export function createBullseyeNavigation(host: BullseyeNavigationHost) {
	/** Roving tab index: exactly one dot is in the page's tab order at a time. */
	let activeDotIndex = $state(0);

	function focusDot(index: number) {
		const clamped = Math.min(Math.max(index, 0), host.dotCount() - 1);
		activeDotIndex = clamped;
		host.dotElements[clamped]?.focus();
	}

	function handleDotKeydown(event: KeyboardEvent, index: number, worker: Worker) {
		if (event.key === 'Escape') {
			host.onhide();
			return;
		}
		/* The click only pins the name the dot already shows on focus, so Enter and
		   Space give that same toggle without a pointer. */
		if (event.key === 'Enter' || event.key === ' ') {
			event.preventDefault();
			const element = host.dotElements[index];
			if (element) host.ontoggle(worker, element);
			return;
		}
		const step = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[event.key];
		if (step === undefined) {
			if (event.key === 'Home') {
				event.preventDefault();
				focusDot(0);
			} else if (event.key === 'End') {
				event.preventDefault();
				focusDot(host.dotCount() - 1);
			}
			return;
		}
		event.preventDefault();
		focusDot(index + step);
	}

	return {
		get activeDotIndex() {
			return activeDotIndex;
		},
		set activeDotIndex(index: number) {
			activeDotIndex = index;
		},
		handleDotKeydown
	};
}
