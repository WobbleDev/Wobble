import { SvelteMap } from 'svelte/reactivity';
import { groupPageRange } from './paging/page-math.ts';
import { createBreakdownPaging } from './paging/breakdown-card.svelte.ts';
import { groupRowKey, type GroupReading } from './support-summary.ts';

/** Stable group identity across regrouping and expansion: attributeId + groupRowKey (incl. remainder). */
export function groupIdentityKey(
	group: Pick<GroupReading, 'attributeId' | 'answerId' | 'remainder'>
): string {
	return `${group.attributeId}::${groupRowKey(group)}`;
}

const EASE_OUT = 'cubic-bezier(0.22, 1, 0.36, 1)';
const MOVE_DURATION_MS = 200;
const ENTER_DURATION_MS = 150;

/**
 * The By Attribute card's page behaviour: the paging factory plus what the card reads
 * from it (the visible range, the visible rows, whether the footer shows). The grouping
 * identity is the Attribute choice plus the ids of its unexpanded groups, so a data
 * change that keeps the same groups leaves the page where the reader left it, and
 * opening or closing a branch in place does not send the reader back to the first page.
 * The rows themselves are what the pager measures, so it re-measures when they change.
 */
export interface OverviewBreakdownCardHost {
	attributeId(): string | undefined;
	/** The unexpanded groups' ids: the identity of the reading, whatever is open. */
	groupIds(): readonly string[];
	/** The displayed rows' keys, branches open or not. */
	rowKeys(): readonly string[];
}

export function createOverviewBreakdownCard(host: OverviewBreakdownCardHost) {
	const groupingKey = $derived((host.attributeId() ?? '') + '|' + host.groupIds().join(','));
	const rowsKey = $derived(host.rowKeys().join(','));
	const paging = createBreakdownPaging({ groupingKey: () => groupingKey });
	const range = $derived(groupPageRange(paging.pages, paging.page));
	const visibleRows = $derived(paging.pages[paging.page] ?? []);
	/* The footer stays once measured while groups remain: a single page reads its
	   own range without the navigation buttons, so the note always matches what is shown. */
	const showFooter = $derived(paging.ready && range.total > 0);

	const previousTops = new SvelteMap<string, number>();
	const activeAnimations = new SvelteMap<HTMLElement, Animation>();
	let lastRowsKey = '';
	let lastPage = -1;

	function cancelAllAnimations() {
		for (const anim of activeAnimations.values()) {
			anim.cancel();
		}
		activeAnimations.clear();
	}

	function snapshot(list: HTMLElement | undefined) {
		previousTops.clear();
		if (!list) return;
		for (const row of list.querySelectorAll<HTMLElement>('[data-group-identity]')) {
			if (row.classList.contains('off-page')) continue;
			const id = row.dataset.groupIdentity;
			if (!id) continue;
			const content = row.querySelector<HTMLElement>('[data-group-content]') ?? row;
			previousTops.set(id, content.getBoundingClientRect().top);
		}
	}

	function animate(list: HTMLElement | undefined, reducedMotion: boolean) {
		if (!list || reducedMotion) {
			cancelAllAnimations();
			previousTops.clear();
			lastRowsKey = rowsKey;
			lastPage = paging.page;
			return;
		}
		const pageChanged = lastPage !== -1 && lastPage !== paging.page;
		const rowsChanged = lastRowsKey !== '' && lastRowsKey !== rowsKey;
		lastPage = paging.page;
		lastRowsKey = rowsKey;
		if (pageChanged || !rowsChanged) {
			cancelAllAnimations();
			previousTops.clear();
			return;
		}
		const rows = [...list.querySelectorAll<HTMLElement>('[data-group-identity]')].filter(
			(row) => !row.classList.contains('off-page')
		);
		const surviving = rows.some((row) => {
			const id = row.dataset.groupIdentity;
			return id !== undefined && previousTops.has(id);
		});
		const nextTops = new SvelteMap<string, number>();
		const targets: Array<{ id: string; content: HTMLElement; paintedOffset: number }> = [];
		const toCancel: Animation[] = [];
		for (const row of rows) {
			const id = row.dataset.groupIdentity;
			if (!id) continue;
			const content = row.querySelector<HTMLElement>('[data-group-content]') ?? row;
			const running = activeAnimations.get(content);
			let paintedOffset = 0;
			if (running) {
				const style = getComputedStyle(content);
				if (style.transform && style.transform !== 'none') {
					paintedOffset = new DOMMatrixReadOnly(style.transform).m42;
				}
				toCancel.push(running);
				activeAnimations.delete(content);
			}
			targets.push({ id, content, paintedOffset });
		}
		for (const running of toCancel) running.cancel();

		const pending: Array<{
			id: string;
			content: HTMLElement;
			finalTop: number;
		}> = [];
		for (const { id, content, paintedOffset } of targets) {
			const finalTop = content.getBoundingClientRect().top - paintedOffset;
			nextTops.set(id, finalTop);
			pending.push({ id, content, finalTop });
		}

		for (const { id, content, finalTop } of pending) {
			if (typeof content.animate !== 'function') continue;

			const prevTop = surviving ? previousTops.get(id) : undefined;
			if (prevTop !== undefined) {
				const dy = prevTop - finalTop;
				if (Math.abs(dy) >= 0.5) {
					const anim = content.animate(
						[{ transform: `translateY(${dy}px)` }, { transform: 'translateY(0)' }],
						{ duration: MOVE_DURATION_MS, easing: EASE_OUT }
					);
					activeAnimations.set(content, anim);
					anim.onfinish = () => {
						if (activeAnimations.get(content) === anim) activeAnimations.delete(content);
					};
				}
			} else {
				const anim = content.animate(
					[{ transform: 'translateY(4px)' }, { transform: 'translateY(0)' }],
					{ duration: ENTER_DURATION_MS, easing: EASE_OUT }
				);
				activeAnimations.set(content, anim);
				anim.onfinish = () => {
					if (activeAnimations.get(content) === anim) activeAnimations.delete(content);
				};
			}
		}
		previousTops.clear();
		for (const [id, top] of nextTops) previousTops.set(id, top);
	}

	return {
		paging,
		get groupingKey() {
			return groupingKey;
		},
		get range() {
			return range;
		},
		get visibleRows() {
			return visibleRows;
		},
		get showFooter() {
			return showFooter;
		},
		syncGrouping: () => paging.syncGrouping(),
		observe: (body: HTMLElement | undefined, footer: HTMLElement | undefined) => {
			void groupingKey;
			void rowsKey;
			return paging.observe(body, footer);
		},
		snapshot,
		animate,
		resetAnimations: () => {
			cancelAllAnimations();
			previousTops.clear();
		}
	};
}
