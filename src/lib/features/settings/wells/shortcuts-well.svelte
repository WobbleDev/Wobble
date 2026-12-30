<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	import { shortcutGroups } from '../shortcut-metadata.ts';
	import SettingsWell from '../settings-well.svelte';

	const groups = $derived(shortcutGroups());
</script>

<SettingsWell
	id="shortcuts"
	title={m.settings_shortcuts_title()}
	description={m.settings_shortcuts_description()}
>
	<div
		class="grid grid-cols-[repeat(auto-fit,minmax(min(100%,17rem),1fr))] gap-px border-t border-rule bg-rule"
	>
		{#each groups as group (group.name)}
			<div class="grid min-w-0 content-start gap-2 bg-panel px-5 py-4">
				<h3 class="key">{group.name}</h3>
				<dl class="grid gap-x-8 gap-y-1">
					{#each group.items as item (item.action)}
						<div
							class="flex min-w-0 flex-wrap items-baseline justify-between gap-x-2 gap-y-1 py-1.5"
						>
							<dt class="min-w-0 text-sm text-ink-2">{item.action}</dt>
							<dd class="ms-auto flex flex-wrap justify-end gap-1">
								{#each item.keys as key (key)}
									<kbd
										class="grid min-h-6 min-w-6 place-items-center rounded-control border border-rule-strong bg-inset px-1.5 font-mono text-xs text-ink-2"
									>
										{key}
									</kbd>
								{/each}
							</dd>
						</div>
					{/each}
				</dl>
			</div>
		{/each}
	</div>
</SettingsWell>
