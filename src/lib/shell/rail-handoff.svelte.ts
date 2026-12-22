export type RailCrossing = 'collapsed' | 'expanded' | null;

/**
 * Pure decision for whether a mobile predicate update crossed the rail breakpoint.
 */
export function detectRailCrossing(previous: boolean, next: boolean): RailCrossing {
	if (previous === next) return null;
	return next ? 'collapsed' : 'expanded';
}

export type RailHandoffHost = {
	readonly isMobile: boolean;
	readonly openMobile: boolean;
	closeDrawer: () => void;
	readonly reducedMotion: boolean;
};

/**
 * Owns focus handoff and incoming reveal across the desktop-rail <-> mobile-menu
 * breakpoint. Cancels any pending focus transfer if another crossing occurs.
 * @public Used by excluded vendored primitive under `src/lib/components/ui/sidebar/`.
 */
export function createRailHandoff(host: () => RailHandoffHost) {
	let initialized = false;
	let previousMobile = false;
	let pendingFrame: number | null = null;
	let railReveal = $state(false);
	let menuReveal = $state(false);
	let revealTimer: ReturnType<typeof setTimeout> | undefined;

	function cancelPending() {
		if (pendingFrame !== null) {
			cancelAnimationFrame(pendingFrame);
			pendingFrame = null;
		}
		clearTimeout(revealTimer);
	}

	function triggerReveal(which: 'rail' | 'menu') {
		clearTimeout(revealTimer);
		railReveal = false;
		menuReveal = false;
		const menuBtn =
			typeof document !== 'undefined'
				? document.querySelector<HTMLElement>('[data-nav-menu-trigger]')
				: null;
		menuBtn?.removeAttribute('data-rail-enter');
		if (host().reducedMotion) return;
		if (which === 'rail') {
			railReveal = true;
		} else {
			menuReveal = true;
			menuBtn?.setAttribute('data-rail-enter', 'menu');
		}
		revealTimer = setTimeout(() => {
			railReveal = false;
			menuReveal = false;
			menuBtn?.removeAttribute('data-rail-enter');
		}, 180);
	}

	return {
		get railReveal() {
			return railReveal;
		},
		get menuReveal() {
			return menuReveal;
		},
		sync() {
			const { isMobile, openMobile, closeDrawer } = host();
			if (!initialized) {
				initialized = true;
				previousMobile = isMobile;
				return;
			}
			const crossing = detectRailCrossing(previousMobile, isMobile);
			previousMobile = isMobile;
			if (!crossing) return;

			cancelPending();

			if (typeof document === 'undefined') return;
			const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
			const focusInSidebar = Boolean(active?.closest('[data-slot="sidebar"]'));
			const activeNavId =
				active?.closest<HTMLElement>('[data-nav-item-id]')?.dataset.navItemId ?? null;
			const focusInWorksite = Boolean(active?.closest('[data-worksite-trigger]'));

			if (crossing === 'collapsed') {
				triggerReveal('menu');
				if (focusInSidebar) {
					pendingFrame = requestAnimationFrame(() => {
						pendingFrame = null;
						document.querySelector<HTMLElement>('[data-nav-menu-trigger]')?.focus();
					});
				}
				return;
			}

			// Crossing back to desktop rail: always close any open drawer first.
			if (openMobile) closeDrawer();
			triggerReveal('rail');
			if (focusInSidebar || openMobile) {
				pendingFrame = requestAnimationFrame(() => {
					pendingFrame = null;
					const desktopRail = document.querySelector<HTMLElement>(
						'[data-slot="sidebar"]:not([data-mobile="true"])'
					);
					if (!desktopRail) return;
					if (activeNavId) {
						const link = desktopRail.querySelector<HTMLElement>(
							`[data-nav-item-id="${CSS.escape(activeNavId)}"] a`
						);
						if (link) {
							link.focus();
							return;
						}
					}
					if (focusInWorksite) {
						const switcher = desktopRail.querySelector<HTMLElement>('[data-worksite-trigger]');
						if (switcher) {
							switcher.focus();
							return;
						}
					}
					if (focusInSidebar) {
						desktopRail
							.querySelector<HTMLElement>('a[aria-current="page"], [data-worksite-trigger]')
							?.focus();
					}
				});
			}
		},
		dispose() {
			cancelPending();
		}
	};
}
