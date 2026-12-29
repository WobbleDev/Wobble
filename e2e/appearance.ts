import type { Page } from '@playwright/test';

/** Appearance as the document root carries it; `dark` is the class, the rest are `data-*`. */
type RootAppearance = {
	dark?: boolean;
	density?: 'compact' | 'standard' | 'comfortable';
	textSize?: '100' | '110' | '125' | '150';
	motion?: 'reduce';
	contrast?: 'on' | 'off';
	assessmentPalette?: 'colorblind' | 'default';
};

/**
 * Sets appearance on the document root and keeps it there until the page reloads.
 *
 * `regular` and `ui` specs may not write settings, so they set what the CSS reads instead.
 * The shell puts the saved settings back on the root each time it refreshes them (a second
 * after load, then every few seconds), so a value written once can be gone, or the layout
 * caught changing back, by the time the test reads the screen.
 *
 * Returns once the layout has settled. Reduced motion shortens transitions to 0.01ms rather
 * than removing them, so for a few frames after a change boxes still read their old or
 * halfway sizes (#725). Only rendered elements count: inside a closed `<details>`, Chromium
 * can keep a transition listed for good, running or finished, and no box there is on screen
 * to read (#727, #728).
 */
export async function holdRootAppearance(page: Page, appearance: RootAppearance): Promise<void> {
	await page.evaluate((wanted) => {
		const root = document.documentElement;
		const view = window as Window & { heldAppearance?: typeof wanted };
		const apply = () => {
			const { dark, ...data } = view.heldAppearance!;
			if (dark !== undefined && root.classList.contains('dark') !== dark)
				root.classList.toggle('dark', dark);
			for (const [name, value] of Object.entries(data))
				if (root.dataset[name] !== value) root.dataset[name] = value;
		};
		// One watcher per page: two holding different values would undo each other for ever.
		if (!view.heldAppearance) {
			view.heldAppearance = {};
			new MutationObserver(apply).observe(root, { attributes: true });
		}
		Object.assign(view.heldAppearance, wanted);
		apply();
	}, appearance);
	await page.waitForFunction(
		() =>
			!document
				.getAnimations()
				.some(
					(animation) =>
						animation instanceof CSSTransition &&
						(animation.effect as KeyframeEffect).target!.checkVisibility()
				),
		undefined,
		{ polling: 'raf' }
	);
}
