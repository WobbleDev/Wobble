<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';

	let {
		seconds,
		onStayUnlocked
	}: {
		seconds: number | null;
		onStayUnlocked: () => void;
	} = $props();
</script>

<!-- Always in the page: a screen reader announces a change to a live region, not one that
     arrives already filled. No status role: that would put an empty status on every screen. -->
<p class="sr-only" aria-live="polite" aria-atomic="true">
	{seconds === null ? '' : m.app_lock_idle_warning_sr()}
</p>

{#if seconds !== null}
	<div
		data-idle-lock-warning=""
		class="fixed right-4 bottom-20 z-40 flex max-w-[calc(100vw-2rem)] flex-wrap items-center justify-between gap-3 rounded-surface border border-rule-strong bg-panel px-4 py-3 text-sm text-ink shadow-lg"
	>
		<p class="font-medium tabular-nums">
			{m.app_lock_idle_warning({ seconds: String(seconds) })}
		</p>
		<Button type="button" variant="outline" size="sm" tapTarget="compact" onclick={onStayUnlocked}>
			{m.app_lock_stay_unlocked()}
		</Button>
	</div>
{/if}
