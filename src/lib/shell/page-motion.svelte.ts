import { untrack } from 'svelte';
import type { Attachment } from 'svelte/attachments';
import { page } from '$app/state';
import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
import { reducedMotion } from '#lib/shell/motion.svelte.ts';

/**
 * The page's entrance after a navigation or a Worksite switch. The pad fills the
 * scrollport, so it enters from just above the resting position and the translation never
 * adds a scrollbar to an otherwise fitted page.
 */
export function createPageMotion(
	worksiteId: () => string | undefined,
	overviewIsEntering: () => boolean
): Attachment<HTMLElement> {
	return (node) => {
		let previousPath = untrack(() => page.url.pathname);
		let previousWorksite = untrack(() => worksiteId());
		$effect(() => {
			const path = page.url.pathname;
			const worksite = worksiteId();
			const switched = previousWorksite !== worksite;
			const navigated = previousPath !== path;
			previousPath = path;
			previousWorksite = worksite;
			if ((!switched && !navigated) || reducedMotion()) return;
			// Overview has its own entrance for a new Worksite.
			if (path === '/overview' && overviewIsEntering()) return;
			const animation = node.animate(
				[
					{ opacity: switched ? 0.4 : 0.68, translate: switched ? '0 0' : '0 -4px' },
					{ opacity: 1, translate: '0 0' }
				],
				{ duration: MOTION_MS.base, easing: 'ease-out' }
			);
			return () => animation.cancel();
		});
	};
}
