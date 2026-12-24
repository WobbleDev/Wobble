import type { createBullseyeChartBackdrop } from '#lib/features/overview/bullseye-chart-backdrop.svelte.ts';
import type { createOverviewEntranceAnimationController } from '#lib/features/overview/overview-entrance-animation.svelte.ts';
import type { createOverviewFocus } from '#lib/features/overview/overview-focus.svelte.ts';
import type { PanCapability } from '#lib/hooks/pan-capability.svelte.ts';

/**
 * When the Overview's entrance starts and settles, and when its focus returns to rest.
 * Call during the frame's initialisation: it registers effects, in this order.
 */
export function createOverviewEffects({
	worksiteId,
	isOverview,
	overviewEntranceAnimation,
	panCapability,
	chartBackdrop,
	focus
}: {
	worksiteId: () => string | undefined;
	isOverview: () => boolean;
	overviewEntranceAnimation: ReturnType<typeof createOverviewEntranceAnimationController>;
	panCapability: PanCapability;
	chartBackdrop: ReturnType<typeof createBullseyeChartBackdrop>;
	focus: ReturnType<typeof createOverviewFocus>;
}) {
	$effect(() => {
		const activeWorksiteId = worksiteId() ?? null;
		const generationBefore = overviewEntranceAnimation.generation;
		overviewEntranceAnimation.observe(activeWorksiteId);
		if (overviewEntranceAnimation.generation !== generationBefore && activeWorksiteId === null) {
			overviewEntranceAnimation.settle();
		}
	});

	$effect(() => {
		if (!isOverview() && overviewEntranceAnimation.state === 'running')
			overviewEntranceAnimation.settle();
		if (
			isOverview() &&
			panCapability.reducedMotion &&
			overviewEntranceAnimation.state === 'running'
		) {
			overviewEntranceAnimation.settle();
		}
	});

	/* Focus returns to rest on every Overview entrance animation, as the zoom does; and when
	   the chart backdrop goes away mid-focus, so the dashboard never sits slid and inert
	   where the fitted chart is drawn instead. The generation read subscribes the
	   reset to entrance animations claimed on this route too: switching Worksites claims a
	   new generation without a navigation. */
	$effect(() => {
		void overviewEntranceAnimation.generation;
		focus.resetOnEntranceAnimation();
	});
	$effect(() => {
		if (!chartBackdrop.shown) focus.blur();
	});
}
