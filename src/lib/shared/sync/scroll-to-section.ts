/**
 * Viewport-safe section scrolling. The shell's main column is overflow-hidden, which
 * `scrollIntoView` still scrolls, sliding the header and page title out of view. This
 * targets `[data-scroll-viewport]` directly instead.
 */
export function scrollToSection(
	id: string,
	options: { reducedMotion?: boolean; highlight?: boolean } = {}
): boolean {
	const target = document.getElementById(id);
	const viewport = document.querySelector<HTMLElement>('[data-scroll-viewport]');
	if (!target || !viewport) return false;

	// Open a folded section before measuring it, so a jump also reveals its controls.
	const disclosure = target.querySelector<HTMLDetailsElement>(
		':scope > details[data-section-disclosure]'
	);
	if (disclosure) {
		disclosure.open = true;
		disclosure.querySelector('summary')?.focus({ preventScroll: true });
	}
	const margin = Number.parseFloat(getComputedStyle(target).scrollMarginTop) || 0;
	const offset = target.getBoundingClientRect().top - viewport.getBoundingClientRect().top;
	viewport.scrollTo({
		top: viewport.scrollTop + offset - margin,
		behavior: options.reducedMotion ? 'auto' : 'smooth'
	});
	if (options.highlight && !options.reducedMotion) {
		target.classList.remove('sync-anchor-highlight');
		// Restart the animation when the same target is jumped to twice.
		void target.offsetWidth;
		target.classList.add('sync-anchor-highlight');
		target.addEventListener('animationend', function clear(event) {
			if (event.target !== target || event.animationName !== 'sync-anchor-fade') return;
			target.classList.remove('sync-anchor-highlight');
			target.removeEventListener('animationend', clear);
		});
	}
	return true;
}

/** Scrolls to the section named by a URL hash, once the route has rendered it. */
export function scrollToCurrentHash(
	options: { reducedMotion?: boolean; highlight?: boolean } = {}
): boolean {
	const id = window.location.hash.replace(/^#/, '');
	if (!id) return false;
	try {
		return scrollToSection(decodeURIComponent(id), options);
	} catch {
		return false;
	}
}
