import { SvelteSet } from 'svelte/reactivity';

export type MarkerBounds = {
	top: number;
	height: number;
};

/**
 * Computes the active item's top offset and height relative to its containing list.
 * Pure calculation so the geometry can be verified directly in Vitest.
 */
export function measureMarkerBounds(
	listTop: number,
	itemTop: number,
	itemHeight: number
): MarkerBounds {
	return {
		top: itemTop - listTop,
		height: itemHeight
	};
}

export type MarkerHost = {
	readonly activeId: string | null;
	readonly reducedMotion: boolean;
};

const rootObservers = new SvelteSet<() => void>();
let sharedRootObserver: MutationObserver | null = null;

function subscribeRootAppearance(cb: () => void): () => void {
	if (typeof MutationObserver === 'undefined' || typeof document === 'undefined') {
		return () => {};
	}
	rootObservers.add(cb);
	if (!sharedRootObserver) {
		sharedRootObserver = new MutationObserver(() => {
			for (const fn of rootObservers) fn();
		});
		sharedRootObserver.observe(document.documentElement, {
			attributes: true,
			attributeFilter: ['data-density', 'data-text-size']
		});
	}
	return () => {
		rootObservers.delete(cb);
		if (rootObservers.size === 0 && sharedRootObserver) {
			sharedRootObserver.disconnect();
			sharedRootObserver = null;
		}
	};
}

/**
 * Owns one measured active-destination fill inside a contiguous navigation list.
 * Moves between buttons in the same list over 200ms ease-out; trades opacity across
 * separated lists in 100ms without travelling through blank space; places immediately
 * on initial mount, resize, font load, or density change.
 */
export function createNavigationMarker(host: () => MarkerHost) {
	let initialized = false;
	let previousActiveId: string | null = null;
	let listNode: HTMLElement | null = null;
	let markerNode: HTMLElement | null = null;

	function apply(animateMove: boolean) {
		if (!listNode || !markerNode) return;
		const { activeId, reducedMotion } = host();
		const activeEl = activeId
			? listNode.querySelector<HTMLElement>(`[data-nav-item-id="${CSS.escape(activeId)}"]`)
			: null;

		if (!activeEl) {
			markerNode.style.opacity = '0';
			markerNode.style.transition =
				initialized && !reducedMotion ? 'opacity var(--motion-immediate) var(--ease-out)' : 'none';
			previousActiveId = null;
			initialized = true;
			return;
		}

		const listRect = listNode.getBoundingClientRect();
		const itemRect = activeEl.getBoundingClientRect();
		const { top, height } = measureMarkerBounds(listRect.top, itemRect.top, itemRect.height);

		const sameListMove =
			initialized && previousActiveId !== null && previousActiveId !== activeId && animateMove;

		if (reducedMotion || !initialized || !animateMove) {
			markerNode.style.transition = 'none';
		} else if (sameListMove) {
			markerNode.style.transition =
				'transform var(--motion-base) var(--ease-out), height var(--motion-base) var(--ease-out), opacity var(--motion-immediate) var(--ease-out)';
		} else {
			markerNode.style.transition = 'opacity var(--motion-immediate) var(--ease-out)';
		}

		markerNode.style.transform = `translateY(${top}px)`;
		markerNode.style.height = `${height}px`;
		markerNode.style.opacity = '1';
		previousActiveId = activeId;
		initialized = true;
	}

	return {
		attachList(node: HTMLElement) {
			listNode = node;
			const observer =
				typeof ResizeObserver !== 'undefined' ? new ResizeObserver(() => apply(false)) : null;
			observer?.observe(node);

			let disposed = false;
			if (typeof document !== 'undefined' && document.fonts?.ready) {
				void document.fonts.ready.then(() => {
					if (!disposed) apply(false);
				});
			}

			const unsubscribe = subscribeRootAppearance(() => apply(false));

			return () => {
				disposed = true;
				observer?.disconnect();
				unsubscribe();
				if (listNode === node) listNode = null;
			};
		},
		attachMarker(node: HTMLElement) {
			markerNode = node;
			// Initial placement runs after layout without animation.
			apply(false);
			return () => {
				if (markerNode === node) markerNode = null;
			};
		},
		sync() {
			apply(true);
		},
		placeImmediately() {
			apply(false);
		}
	};
}
