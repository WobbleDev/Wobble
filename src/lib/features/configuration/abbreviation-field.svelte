<script lang="ts">
	import { Input } from '#lib/components/ui/input/index.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { cn } from '#lib/utils.ts';
	import { ABBREVIATION_LIMIT, graphemeCount } from '#lib/shared/text/abbreviation.ts';

	type Props = {
		/** The value's name, for the accessible name. */
		name: string;
		/** What the field shows when it is not being typed in: the edited form or the suggestion. */
		shown: string;
		/** An edited form is drawn normally; a generated one is greyed. */
		edited: boolean;
		disabled: boolean;
		onInput: (text: string) => void;
		/** First colliding sibling's display name for advisory feedback, or empty. */
		collisionName?: string;
		/** List and detail: a small chip in the Abbr column rather than a bordered field. */
		chip?: boolean;
	};

	let {
		name,
		shown,
		edited,
		disabled,
		onInput,
		collisionName = '',
		chip = false
	}: Props = $props();

	/** While the field has focus it shows what is typed, even when that is blank. */
	let typing = $state<string | null>(null);
	/** One-shot polite announcement emitted on blur when an advisory collision remains. */
	let blurAnnouncement = $state('');
	const text = $derived(typing ?? shown);
	const count = $derived(graphemeCount(text.trim()));
	const tooLong = $derived(count > ABBREVIATION_LIMIT);
	const collisionText = $derived(
		!tooLong && collisionName ? m.configuration_abbreviation_collision({ name: collisionName }) : ''
	);
	const hintId = $props.id();
	const hasHint = $derived(tooLong || Boolean(collisionText));

	$effect(() => {
		if (!collisionText) blurAnnouncement = '';
	});

	function giveFocusBack(input: HTMLInputElement) {
		input.closest<HTMLElement>('[role="treeitem"]')?.focus();
	}

	function handleKeydown(event: KeyboardEvent & { currentTarget: HTMLInputElement }) {
		if (event.key !== 'Enter' && event.key !== 'Escape') return;
		event.preventDefault();
		event.stopPropagation();
		giveFocusBack(event.currentTarget);
	}
</script>

<!-- The count sits inside the field; the reserved 1.125rem hint line sits below and wraps without overlay. -->
<div class={cn('grid shrink-0 gap-0.5', chip ? 'w-full' : 'w-[7.5rem] @max-[24rem]:w-[5rem]')}>
	<div
		class={cn(
			'relative w-full rounded-control',
			tooLong && 'bg-state-error/10 ring-1 ring-state-error'
		)}
	>
		<Input
			value={text}
			class={cn(
				'h-7 min-h-0 border border-transparent bg-transparent px-2 text-xs transition-[color,box-shadow,background-color,border-color] hover:border-rule-strong focus-visible:border-rule-strong max-md:min-h-tap coarse:min-h-tap',
				chip &&
					'h-6 min-h-0 w-full rounded-sm px-1 text-center font-mono text-[0.6875rem] font-medium tracking-[0.06em] text-ink max-md:min-h-tap lg:min-h-0 coarse:min-h-tap',
				// A generated suggestion is greyed; an edited one is drawn at full strength.
				!edited && typing === null && 'text-ink-3',
				(typing !== null || tooLong) && (chip ? 'pr-7 text-left' : 'pr-9')
			)}
			size={chip ? Math.min(Math.max(count, 4), ABBREVIATION_LIMIT + 4) : undefined}
			aria-label={m.configuration_abbreviation_aria({ name })}
			aria-invalid={tooLong || undefined}
			aria-describedby={hasHint ? hintId : undefined}
			data-testid="abbreviation-field"
			data-origin={edited ? 'edited' : 'generated'}
			data-action="abbreviation"
			tabindex={-1}
			{disabled}
			oninput={(event) => {
				typing = event.currentTarget.value;
				blurAnnouncement = '';
				onInput(event.currentTarget.value);
			}}
			onfocus={(event) => event.currentTarget.select()}
			onblur={() => {
				typing = null;
				if (collisionText) blurAnnouncement = collisionText;
			}}
			onkeydown={handleKeydown}
		/>
		{#if typing !== null || tooLong}
			<span
				aria-hidden="true"
				data-testid="abbreviation-count"
				class={cn(
					'pointer-events-none absolute top-1/2 right-2 -translate-y-1/2 text-[0.6875rem] tabular-nums',
					tooLong ? 'text-state-error' : 'text-ink-3'
				)}
			>
				{count}/{ABBREVIATION_LIMIT}
			</span>
		{/if}
	</div>
	<p
		id={hasHint ? hintId : undefined}
		data-testid="abbreviation-hint"
		class={cn(
			'min-h-[1.125rem] text-[0.6875rem] leading-[1.125rem] break-words',
			tooLong ? 'text-state-error' : 'text-ink-3',
			chip && 'text-center'
		)}
	>
		{#if tooLong}
			{m.configuration_abbreviation_count({ count, max: ABBREVIATION_LIMIT })}
		{:else if collisionText}
			{collisionText}
		{/if}
	</p>
	<span class="sr-only" aria-live="polite">{blurAnnouncement}</span>
</div>
