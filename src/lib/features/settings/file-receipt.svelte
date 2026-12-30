<script lang="ts">
	import { onDestroy } from 'svelte';
	import CopyLabel from '#lib/shared/ui/copy-label.svelte';
	import FolderOpen from '@lucide/svelte/icons/folder-open';
	import { isDesktopApp } from '#lib/client/call.ts';
	import { Button } from '#lib/components/ui/button/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import DataErrorNotice from './data-error-notice.svelte';
	import { createFileReceipt } from './file-receipt.svelte.ts';
	let { path }: { path: string } = $props();
	const receipt = createFileReceipt(() => path);
	onDestroy(() => receipt.copy.dispose());
</script>

<code
	data-selectable
	class="prose-value min-w-0 rounded-control bg-inset px-3 py-2 font-mono text-xs leading-5 break-all text-ink-2 select-text"
>
	{path}
</code>
<div class="flex flex-wrap gap-2">
	<Button
		type="button"
		variant="outline"
		tapTarget="regular"
		onclick={() => void receipt.copy.copy(path)}
	>
		<CopyLabel
			copiedLabel={m.settings_copied()}
			copied={receipt.copy.copied}
			label={m.settings_copy_path()}
		/>
	</Button>
	{#if isDesktopApp()}
		<Button
			type="button"
			variant="outline"
			tapTarget="regular"
			disabled={receipt.revealing}
			onclick={() => void receipt.reveal()}
		>
			<FolderOpen aria-hidden="true" class="size-4" />{m.settings_show_in_finder()}
		</Button>
	{/if}
</div>
{#if receipt.copy.error}<p role="alert" class="text-sm text-state-error">
		{receipt.copy.error}
	</p>{/if}
{#if receipt.error}<DataErrorNotice error={receipt.error} />{/if}
