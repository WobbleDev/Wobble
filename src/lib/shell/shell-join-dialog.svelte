<script lang="ts">
	import type { createJoinDialogHost } from '#lib/shared/sync/join-dialog-host.svelte.ts';
	import JoinWorksiteDialog from '#lib/shared/sync/join-worksite-dialog.svelte';

	let { host }: { host: ReturnType<typeof createJoinDialogHost> } = $props();
</script>

{#if host.current}
	{@const session = host.current}
	{#key session.id}
		<JoinWorksiteDialog
			open={true}
			replace={session.mode === 'replace'}
			sessionId={session.id}
			onOpenChange={(next) => {
				if (!next) host.close(session.id);
			}}
		/>
	{/key}
{/if}
