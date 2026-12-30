<script module lang="ts">
	import { resolve } from '$app/paths';
	import { core } from '#lib/client/generated/core.ts';
	import { createFirstWorksiteSetup } from '#lib/features/overview/first-worksite.svelte.ts';
	import { appliedLocale } from '#lib/i18n/locale.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { activeWorksite } from '#lib/shell/active-worksite.ts';
	import { withQuery } from '#lib/shared/app/navigation.ts';

	/** The setup behind this screen. The frame holds it, so what it has created outlives
	 *  the screen. */
	export function createShellFirstWorksite() {
		let createdWorksiteId = '';
		const firstWorksite = createFirstWorksiteSetup({
			create: async () => {
				const created = await core.createWorksite({ templateLocale: appliedLocale() });
				createdWorksiteId = created.id;
			},
			navigate: () =>
				activeWorksite.open(createdWorksiteId, {
					goto: withQuery(resolve('/overview'), { setup: '1' })
				}),
			createFailedText: () => m.onboarding_create_failed()
		});
		return firstWorksite;
	}
</script>

<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.ts';

	let { firstWorksite }: { firstWorksite: ReturnType<typeof createShellFirstWorksite> } = $props();
</script>

<!-- Almost the only control on the Overview empty shell, so it has to re-enable the pointer
     the bullseye chart backdrop's pass-through takes away; the page's own controls do the
     same where they sit. Without this the button is unhittable on /overview. -->
<section
	class="pointer-events-auto m-auto flex w-full max-w-md flex-col items-center justify-center gap-4 rounded-surface bg-panel p-6 text-center shadow-surface sm:p-8"
>
	<h2 class="text-2xl font-semibold tracking-headline">
		{m.onboarding_create_title()}
	</h2>
	<p class="max-w-md text-sm text-ink-3">
		{m.empty_create_worksite_body()}
	</p>
	<Button
		class="mt-1 min-h-tap w-full whitespace-normal sm:w-auto sm:min-w-44"
		onclick={() =>
			void (firstWorksite.created ? firstWorksite.continueSetup() : firstWorksite.create())}
		disabled={firstWorksite.creating || firstWorksite.navigating}
	>
		{firstWorksite.creating
			? m.onboarding_creating()
			: firstWorksite.created
				? m.onboarding_continue_setup()
				: m.empty_new_worksite()}
	</Button>
	{#if firstWorksite.error}
		<p role="alert" class="text-sm text-state-error">{firstWorksite.error}</p>
	{/if}
</section>
