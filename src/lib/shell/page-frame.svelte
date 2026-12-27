<script lang="ts">
	import type { Snippet } from 'svelte';
	import type { Attachment } from 'svelte/attachments';
	import { frameClassesFor, viewportClassesFor, type PageLayout } from '#lib/shell/page-frame.ts';

	type Props = {
		layout: PageLayout;
		viewportAttach?: Attachment<HTMLElement>;
		motionAttach?: Attachment<HTMLElement>;
		children: Snippet;
	};

	let { layout, viewportAttach, motionAttach, children }: Props = $props();
</script>

<div
	data-testid="tab-scroll-viewport"
	data-scroll-viewport
	data-page-viewport
	data-page-layout={layout}
	{@attach viewportAttach}
	class={viewportClassesFor(layout)}
>
	<div
		data-page-frame
		data-page-layout={layout}
		{@attach motionAttach}
		style="--page-frame-inset: 0px;"
		class={frameClassesFor(layout)}
	>
		<div data-page-content class="flex min-h-0 min-w-0 flex-1 flex-col">
			{@render children()}
		</div>
	</div>
</div>
