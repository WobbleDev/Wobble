<script lang="ts">
	import { Button } from '#lib/components/ui/button/index.ts';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS } from '#lib/shell/motion-tokens.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	let moved = $state(false);
	let sample = $state<HTMLElement>();
	function demonstrate() {
		moved = !moved;
		if (!sample) return;
		for (const a of sample.getAnimations()) a.cancel();
		if (!reducedMotion())
			sample.animate([{ translate: moved ? '-1.25rem' : '1.25rem' }, { translate: '0' }], {
				duration: MOTION_MS.slow,
				easing: 'ease-out'
			});
	}
	import { getContext } from 'svelte';
	import {
		appSettingsContextKey,
		isReduceMotionPreference,
		isTextSizePreference,
		type AppSettingsContext
	} from '#lib/shared/app/app-settings.ts';
	import { m } from '#lib/paraglide/messages.js';
	import type { Choice } from '../choice.ts';
	import Picker from '../picker.svelte';
	import PreferencePreview from '../preference-preview.svelte';
	import SettingsRow from '../settings-row.svelte';
	import SettingsSwitch from '../settings-switch.svelte';
	import SettingsWell from '../settings-well.svelte';

	const settings = getContext<AppSettingsContext>(appSettingsContextKey);

	const motionOptions = $derived<Choice[]>([
		{ value: 'system', label: m.settings_motion_system() },
		{ value: 'reduce', label: m.settings_motion_reduce() },
		{ value: 'full', label: m.settings_motion_full() }
	]);
	const textSizes = $derived<Choice[]>([
		{ value: '100', label: m.settings_text_size_100() },
		{ value: '110', label: m.settings_text_size_110() },
		{ value: '125', label: m.settings_text_size_125() },
		{ value: '150', label: m.settings_text_size_150() }
	]);
</script>

<SettingsWell
	id="accessibility"
	title={m.settings_accessibility_title()}
	description={m.settings_accessibility_description()}
>
	<SettingsRow
		id="a11y-motion"
		title={m.settings_reduce_motion_title()}
		description={m.settings_reduce_motion_description()}
	>
		<Button size="sm" variant="ghost" onclick={demonstrate} class="min-h-tap lg:min-h-8">
			<span
				aria-hidden="true"
				class="flex w-8 rounded-full bg-inset p-0.5 ring-1 ring-rule-strong"
				class:justify-end={moved}
			>
				<span bind:this={sample} class="size-2 rounded-full bg-ink"></span>
			</span>
			{m.settings_motion_demo()}
		</Button>
		<Picker
			rowId="a11y-motion"
			choices={motionOptions}
			value={settings.reduceMotion}
			onChange={(v) => {
				if (isReduceMotionPreference(v)) void settings.update({ reduceMotion: v });
			}}
		/>
	</SettingsRow>
	<SettingsRow
		id="a11y-contrast"
		title={m.settings_contrast_title()}
		description={m.settings_contrast_description()}
	>
		<PreferencePreview kind="contrast" />
		<SettingsSwitch
			checked={settings.increaseContrast}
			onchange={(checked) => void settings.update({ increaseContrast: checked })}
			labelledby="a11y-contrast-title"
		/>
	</SettingsRow>
	<SettingsRow
		id="a11y-colorblind"
		title={m.settings_colorblind_title()}
		description={m.settings_colorblind_description()}
	>
		<span aria-hidden="true" class="flex items-center gap-1.5">
			{#each ['leader', 'activist', 'supporter', 'disengaged', 'hostile', 'unassessed'] as tone (tone)}
				<SwatchDot color={`var(--assess-${tone})`} class="size-3" />
			{/each}
		</span>
		<SettingsSwitch
			checked={settings.colorBlindAssessments}
			onchange={(checked) => void settings.update({ colorBlindAssessments: checked })}
			labelledby="a11y-colorblind-title"
		/>
	</SettingsRow>
	<SettingsRow
		id="a11y-text"
		title={m.settings_text_size_title()}
		description={m.settings_text_size_description()}
	>
		<PreferencePreview kind="text-size" />
		<Picker
			rowId="a11y-text"
			choices={textSizes}
			value={settings.textSize}
			onChange={(v) => {
				if (isTextSizePreference(v)) void settings.update({ textSize: v });
			}}
			width="sm:w-44"
		/>
	</SettingsRow>
</SettingsWell>
