<script lang="ts">
	import { fly } from 'svelte/transition';
	import { reducedMotion } from '#lib/shell/motion.svelte.ts';
	import { MOTION_MS, transitionParams } from '#lib/shell/motion-tokens.ts';
	import { createDossierScroll } from './worker-dossier.svelte.ts';
	import XIcon from '@lucide/svelte/icons/x';
	import CheckIcon from '@lucide/svelte/icons/check';
	import { Button } from '#lib/components/ui/button/index.ts';
	import SwatchDot from '#lib/shared/ui/swatch-dot.svelte';
	import WorkerIdentity from '#lib/shared/workers/worker-identity.svelte';
	import { assessmentColorFor } from '#lib/shared/workers/assessment.ts';
	import { assessmentLabel } from '#lib/i18n/assessment.ts';
	import { m } from '#lib/paraglide/messages.js';
	import { resolve } from '$app/paths';
	import type { Language, Worker, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
	import { answerDisplay } from './engine/graph.ts';
	import { answerValueReading } from '#lib/shared/text/no-value-reading.ts';

	type Neighbour = {
		id: string;
		name: string;
		assessment: Worker['assessment'];
		relationshipCount: number;
	};

	type Props = {
		worker: Worker;
		neighbours: readonly Neighbour[];
		attributes: readonly WorkerAttributeDefinition[];
		languages: readonly Language[];
		isolated: boolean;
		onSelectNeighbour: (workerId: string) => void;
		onPreview: (workerId: string) => void;
		onIsolate: () => void;
		/** Runs before the link navigates: hands the Worker to the Workers view in memory. */
		onOpenInWorkers: () => void;
		onClose: () => void;
		/** At lg the card floats in the free canvas between the control strip and the bottom bar. */
		dockTop: number;
		dockBottom: number;
	};

	let {
		worker,
		neighbours,
		attributes,
		languages,
		isolated,
		onSelectNeighbour,
		onPreview,
		onIsolate,
		onOpenInWorkers,
		onClose,
		dockTop,
		dockBottom
	}: Props = $props();

	/* The recorded Languages, in the Worksite's vocabulary order. The Worker record is
	   the source; nothing here infers a Language from another field (L1). */
	const recordedLanguages = $derived(
		languages
			.filter((language) => worker.languages.includes(language.id))
			.map((language) => language.name)
	);

	let viewport = $state<HTMLDivElement>();
	let relationshipsList = $state<HTMLUListElement>();
	const scroll = createDossierScroll({
		workerId: () => worker.id,
		viewport: () => viewport,
		list: () => relationshipsList,
		preview: (id) => onPreview(id)
	});
	$effect(scroll.attach);

	const metadataRow = 'flex min-w-0 flex-wrap items-baseline justify-between gap-x-3 gap-y-0.5';

	const metadataKey = 'label prose-value min-w-0 text-ink-3';

	const metadataValue = 'prose-value min-w-0 text-sm text-ink';
</script>

<section
	in:fly={{ x: 10, ...transitionParams(MOTION_MS.base, reducedMotion()) }}
	class="dossier flex max-h-[45%] shrink-0 flex-col gap-3 border-t border-rule bg-panel p-4 lg:absolute lg:top-(--dock-top) lg:right-3 lg:z-20 lg:max-h-[calc(100%-var(--dock-top)-var(--dock-bottom))] lg:w-80 lg:overflow-hidden lg:rounded-surface lg:border-0 lg:shadow-inspector"
	aria-label={m.mapping_worker_record()}
	style:--dock-top="{dockTop}px"
	style:--dock-bottom="{dockBottom}px"
>
	<header class="shrink-0">
		<WorkerIdentity name={worker.name} assessment={worker.assessment}>
			{#snippet assessmentSlot()}
				<p class="num flex items-center gap-2 text-[0.8125rem] text-current">
					<SwatchDot color={assessmentColorFor(worker.assessment)} />
					{neighbours.length === 1
						? m.mapping_worker_meta_one({
								assessment: assessmentLabel(worker.assessment),
								count: neighbours.length
							})
						: m.mapping_worker_meta_other({
								assessment: assessmentLabel(worker.assessment),
								count: neighbours.length
							})}
				</p>
			{/snippet}
			{#snippet actions()}
				<Button
					variant="ghost"
					size="icon-sm"
					class="size-tap shrink-0 p-0 hover:bg-hover md:size-9"
					aria-label={m.mapping_close_worker_record()}
					onclick={onClose}
				>
					<XIcon />
				</Button>
			{/snippet}
		</WorkerIdentity>
	</header>

	<div
		bind:this={viewport}
		class="-mx-1 min-h-0 overflow-y-auto overscroll-contain px-1"
		data-scroll-region
		data-relationships-list
		style:mask-image={scroll.hidden > 0
			? 'linear-gradient(to bottom, #000 calc(100% - 1.25rem), transparent)'
			: undefined}
	>
		<dl class="flex flex-col gap-2">
			{#each attributes as attribute (attribute.id)}
				<div class={metadataRow}>
					<dt class={metadataKey}>{attribute.name}</dt>
					<dd class={metadataValue}>
						{answerValueReading(attribute, answerDisplay(attribute, worker.attributes))}
					</dd>
				</div>
			{/each}
			<div class={metadataRow}>
				<dt class={metadataKey}>{m.domain_languages()}</dt>
				<dd class={metadataValue}>
					{#if recordedLanguages.length > 0}
						{recordedLanguages.join(', ')}
					{:else}
						{m.mapping_no_languages_recorded()}
					{/if}
				</dd>
			</div>
		</dl>

		<div class="mt-3 flex flex-col gap-2 border-t border-ink pt-3">
			<p class="label flex items-baseline gap-1.5 text-ink-3">
				<span>{m.domain_relationships()}</span>
				<span class="num" data-testid="dossier-relationship-count">{neighbours.length}</span>
			</p>
			{#if neighbours.length > 0}
				<ul
					bind:this={relationshipsList}
					class="flex flex-col gap-1 [&>li]:shadow-[inset_0_-1px_var(--rule)]"
				>
					{#each neighbours as neighbour (neighbour.id)}
						<li>
							<!-- Kept raw: a full-width neighbour row with a swatch and a trailing count; no ui control is a list row. -->
							<button
								type="button"
								class="flex min-h-tap w-full items-center gap-2 rounded-item px-2 py-1 text-left text-sm text-ink hover:bg-hover focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-focus md:min-h-9"
								onpointermove={() => onPreview(neighbour.id)}
								onmouseleave={() => onPreview('')}
								onfocus={() => onPreview(neighbour.id)}
								onblur={() => onPreview('')}
								onclick={() => onSelectNeighbour(neighbour.id)}
							>
								<SwatchDot color={assessmentColorFor(neighbour.assessment)} />
								<span class="prose-value min-w-0">{neighbour.name}</span>
								<span class="label num ml-auto shrink-0 text-ink-3">
									{neighbour.relationshipCount}
								</span>
							</button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	</div>
	{#if scroll.hidden > 0}
		<p class="label text-ink-3" data-relationships-more>
			{m.mapping_dossier_more({ count: scroll.hidden })}
		</p>
	{/if}

	<div class="flex shrink-0 flex-wrap gap-2">
		<Button
			variant={isolated ? 'default' : 'outline'}
			size="sm"
			tapTarget="regular"
			aria-pressed={isolated}
			onclick={onIsolate}
		>
			<!-- The name stays "Isolate"; the check and aria-pressed carry the state. -->
			{#if isolated}<CheckIcon aria-hidden="true" />{/if}
			{m.mapping_isolate()}
		</Button>
		<Button
			variant="ghost"
			size="sm"
			tapTarget="regular"
			href={resolve('/workers')}
			onclick={onOpenInWorkers}
		>
			{m.mapping_open_in_workers()}
		</Button>
	</div>
</section>

<style>
	@container map-frame (height < 23rem) {
		.dossier {
			max-height: calc(100% - var(--dock-top) - 0.5rem);
			max-width: calc(100% - 1.5rem);
			padding: 0.5rem;
			gap: 0.5rem;
		}
	}
</style>
