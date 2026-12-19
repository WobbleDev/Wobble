<script lang="ts">
	import { committeeGoalMaximum, committeeGoalMinimum } from '#lib/domain-vocabulary.ts';
	import { untrack } from 'svelte';
	import { confirmChange } from '#lib/shared/ui/confirm-change.ts';
	import { Input } from '#lib/components/ui/input/index.ts';
	import { m } from '#lib/paraglide/messages.js';

	type Props = {
		committeeGoal?: string;
		error: string;
		saving: boolean;
		savedGoal: number;
	};

	let { committeeGoal = $bindable(''), error, saving, savedGoal }: Props = $props();

	let field = $state<HTMLInputElement | null>(null);
	let previous = untrack(() => savedGoal);
	$effect(() => {
		if (previous !== savedGoal) confirmChange(field);
		previous = savedGoal;
	});

	/**
	 * The target reads as one sentence with the number in place of the word itself,
	 * so the input sits where `{count}` would be. A marker no translation can
	 * contain splits the sentence around it and never reaches the DOM.
	 */
	const COUNT_MARKER = '\u2063';
	const sentence = $derived(String(m.configuration_committee_line({ count: COUNT_MARKER })));
	const [beforeCount, afterCount] = $derived(sentence.split(COUNT_MARKER));
</script>

<!--
  The Committee coverage goal is a property of the Worksite, so it reads as a
  sentence directly beneath the Worksite name rather than as a section of its own.
  The input holds the sentence's number, keeping the same id, label, 1–100 rule and
  error handling the standalone field had.
-->
<div class="grid min-w-0 gap-1">
	<label class="sr-only" for="committee-goal">{m.configuration_committee_field()}</label>
	<div class="flex flex-wrap items-center gap-2 text-sm text-ink-2">
		<span>{beforeCount}</span>
		<Input
			id="committee-goal"
			bind:ref={field}
			type="number"
			min={committeeGoalMinimum}
			max={committeeGoalMaximum}
			step="1"
			value={committeeGoal}
			oninput={(event) => (committeeGoal = event.currentTarget.value)}
			class="min-h-tap w-18 bg-inset px-2 text-center font-semibold tabular-nums focus:bg-panel md:min-h-(--control-h)"
			aria-invalid={Boolean(error)}
			aria-describedby={error ? 'committee-goal-error' : undefined}
			disabled={saving}
		/>
		<span>{afterCount}</span>
	</div>
	{#if error}
		<p id="committee-goal-error" class="text-sm text-state-error" role="alert">
			{error}
		</p>
	{/if}
</div>
