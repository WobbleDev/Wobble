import { onMount, setContext, tick, untrack } from 'svelte';
import { page } from '$app/state';
import { core } from '#lib/client/generated/core.ts';
import { listenForSync } from './sync-events.ts';
import { activeWorksite } from '#lib/shell/active-worksite.ts';
import { reducedMotion } from '#lib/shell/motion.svelte.ts';
import { createWorksiteSync, worksiteSyncKey } from '#lib/shared/app/worksite-sync.svelte.ts';
import {
	createJoinDialogHost,
	joinDialogHostKey
} from '#lib/shared/sync/join-dialog-host.svelte.ts';
import { scrollToCurrentHash } from '#lib/shared/sync/scroll-to-section.ts';

/**
 * The frame's side of Sync: its state and join dialog, both shared through context, what
 * they do when the active Worksite changes, and the scroll to a section named in the
 * address. Call during the frame's initialisation: it registers effects, in this order.
 */
export function createShellSync(worksiteId: () => string | undefined, isLocked?: () => boolean) {
	const sync = createWorksiteSync({
		active: () => worksiteId() ?? '',
		loaded: () => worksiteId() ?? '',
		listen: listenForSync,
		status: () => core.syncStatus(null),
		account: () => core.syncAccount(null),
		action: (command) => core.sync(command),
		activate: (id) => activeWorksite.open(id),
		refresh: () => activeWorksite.refresh(),
		isLocked
	});
	function restoreJoinFocus(trigger: HTMLElement | null) {
		void tick().then(() => {
			if (joinHost.current !== null) return;
			const active = document.activeElement;
			// Without a focus of its own the page is on `body`, or on the main area where a mouse press
			// on a button puts it in WebKit.
			const unfocused = !active || active === document.body || active.id === 'main-content';
			if (!unfocused && active.isConnected) return;
			if (
				trigger &&
				trigger.isConnected &&
				!('disabled' in trigger && Boolean((trigger as HTMLButtonElement).disabled))
			) {
				trigger.focus({ preventScroll: true });
				return;
			}
			document.getElementById('main-content')?.focus({ preventScroll: true });
		});
	}
	setContext(worksiteSyncKey, sync);
	const joinHost = createJoinDialogHost({
		activeWorksiteId: () => worksiteId() ?? '',
		progress: sync.joinProgress,
		restoreFocus: restoreJoinFocus
	});
	setContext(joinDialogHostKey, joinHost);
	$effect(() => {
		const id = worksiteId() ?? '';
		untrack(() => {
			joinHost.handleActiveWorksiteChange(id);
		});
	});
	$effect(() => {
		const id = worksiteId();
		untrack(() => {
			if (id !== sync.status?.worksiteId) void sync.load();
		});
	});
	$effect(() => {
		const pathname = page.url.pathname;
		const hash = page.url.hash;
		const activeId = worksiteId();
		untrack(() => {
			if (!hash) return;
			void tick().then(() => {
				let frames = 0;
				const attempt = () => {
					void pathname;
					void activeId;
					const id = decodeURIComponent(hash.slice(1));
					const target = document.getElementById(id);
					if (!target && frames < 60) {
						frames += 1;
						requestAnimationFrame(attempt);
						return;
					}
					if (!target) return;
					scrollToCurrentHash({
						reducedMotion: reducedMotion(),
						highlight: hash === '#sync'
					});
				};
				requestAnimationFrame(attempt);
			});
		});
	});
	onMount(sync.start);
	onMount(() => () => joinHost.dispose());
	return { sync, joinHost };
}
