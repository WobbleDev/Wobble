import { beforeNavigate, goto } from '$app/navigation';
import { page } from '$app/state';
import { exitApp, onQuitRequested, onWindowCloseRequested } from '#lib/client/tauri-window.ts';
import { settleDraftWrites } from '#lib/client/worker-drafts-api.ts';
import { destinationLabel } from '#lib/i18n/route-copy.ts';
import { m } from '#lib/paraglide/messages.js';
import { activeWorksite } from '#lib/shell/active-worksite.ts';
import type { UnsavedChanges, UnsavedIntent } from '#lib/shared/app/unsaved-changes.svelte.ts';

/** "May I leave?": runs the way out at once when nothing is unsaved, and asks first otherwise. */
function leave(unsaved: UnsavedChanges, intent: Omit<UnsavedIntent, 'title'>): void {
	void unsaved.request({ title: m.unsaved_title(), ...intent });
}

/** Quits once the typing and the draft writes on the way have landed. */
async function quit(): Promise<void> {
	await settleDraftWrites();
	await exitApp();
}

/**
 * Guards the ways out of a dirty Configuration draft: leaving the page, reloading, closing
 * the window and quitting. Call during the frame's initialisation: it registers effects.
 */
export function guardUnsavedChanges(
	unsaved: UnsavedChanges,
	isDirty: () => boolean,
	lock?: { isLocked: () => boolean; onQuitBlocked: (kind: 'quit' | 'close') => void }
): void {
	/* A dirty draft cancels the navigation and re-issues it once the reader has
	   answered. Cancelling rather than merely warning is what makes Stay a real
	   Stay: the destination is held as the intent's own callback, so nothing has
	   to remember it, and the resumed navigation is the guard's release — which is
	   why it cannot raise a second prompt. */
	beforeNavigate((navigation) => {
		/* For a link to the address already open, SvelteKit reruns every load, and the root
		   load answers with the data the owner already has. Ask the owner to read again
		   instead. Nothing is left, so a draft stays. */
		if (navigation.type === 'link' && navigation.to?.url.href === location.href) {
			navigation.cancel();
			void activeWorksite
				.refresh()
				.catch((error) => console.error('Could not read the Worksite again.', error));
			return;
		}
		if (unsaved.released) return;
		if (!isDirty()) return;

		const to = navigation.to;
		if (!to) return;
		// A query or hash change is not leaving the draft behind.
		if (to.url.pathname === page.url.pathname) return;

		navigation.cancel();

		const destination = destinationLabel(to.url.pathname);
		leave(unsaved, {
			description: m.unsaved_leave_configuration({ destination }),
			confirmLabel: m.unsaved_discard_and_leave(),
			// The destination is the URL the cancelled navigation already resolved,
			// so there is no route to hand `resolve` here.
			// eslint-disable-next-line svelte/no-navigation-without-resolve -- resolve() takes a route path, not the full URL this resumes.
			run: () => goto(to.url.href)
		});
	});

	/* The platform's own unload warning, registered only while there is something
	   to lose. The copy is the browser's, not ours: a page cannot word it. */
	$effect(() => {
		if (!isDirty()) return;

		const warn = (event: BeforeUnloadEvent) => event.preventDefault();
		window.addEventListener('beforeunload', warn);
		return () => window.removeEventListener('beforeunload', warn);
	});

	/* Cmd+Q, the app menu's Quit and the Dock all arrive as one quit request, and the red
	   button as a close request (WKWebView sends no beforeunload then). Clean, both quit once
	   any draft write on the way has landed; dirty, they ask first. While locked, clean quits
	   and dirty stays locked with a notice rather than showing the dialog over the cover. */
	$effect(() =>
		onQuitRequested(() => {
			if (lock?.isLocked()) {
				if (isDirty()) lock.onQuitBlocked('quit');
				else void quit();
				return;
			}
			leave(unsaved, {
				description: m.unsaved_quit(),
				confirmLabel: m.unsaved_discard_and_quit(),
				run: quit
			});
		})
	);

	$effect(() =>
		onWindowCloseRequested(() => {
			if (lock?.isLocked()) {
				if (isDirty()) lock.onQuitBlocked('close');
				else void quit();
				return;
			}
			leave(unsaved, {
				description: m.unsaved_close(),
				confirmLabel: m.unsaved_discard_and_close(),
				run: quit
			});
		})
	);
}
