import { MOTION_MS } from '#lib/shell/motion-tokens.ts';

type InputModality = 'keyboard' | 'pointer';

let modality: InputModality = 'keyboard';
let modalityInstalled = false;
let activeCleanup: (() => void) | null = null;

/** Starts listening for pointer vs keyboard input so pointer returns skip the landing halo. */
export function installInputModality(): void {
	if (modalityInstalled || typeof window === 'undefined') return;
	modalityInstalled = true;
	window.addEventListener(
		'pointerdown',
		() => {
			modality = 'pointer';
		},
		{ capture: true, passive: true }
	);
	window.addEventListener(
		'keydown',
		(event) => {
			if (event.metaKey || event.ctrlKey || event.altKey) return;
			modality = 'keyboard';
		},
		{ capture: true, passive: true }
	);
}

export function isKeyboardModality(): boolean {
	return modality === 'keyboard';
}

/** Test-only reset for modality and active landing mark. */
export function resetFocusLandingForTest(): void {
	activeCleanup?.();
	activeCleanup = null;
	modality = 'keyboard';
}

/** Removes any active temporary focus-landing mark immediately. */
export function clearFocusLanding(): void {
	activeCleanup?.();
	activeCleanup = null;
}

/**
 * Marks the element where keyboard focus actually landed after closing or completing
 * a surface, so CSS draws one temporary 2px halo settling to 2px offset over 320ms.
 * Cleans up on blur, cancel, animation end, timeout fallback, or the next mark.
 */
export function markFocusLanding(
	target: HTMLElement | null | undefined,
	options: { keyboard?: boolean; durationMs?: number } = {}
): void {
	installInputModality();
	const fromKeyboard = options.keyboard ?? modality === 'keyboard';
	if (!fromKeyboard || !target || !target.isConnected) return;

	clearFocusLanding();
	target.setAttribute('data-focus-landing', '');

	const durationMs = options.durationMs ?? MOTION_MS.slow;
	const cleanup = () => {
		target.removeAttribute('data-focus-landing');
		target.removeEventListener('blur', cleanup);
		target.removeEventListener('animationend', cleanup);
		target.removeEventListener('animationcancel', cleanup);
		clearTimeout(timer);
		if (activeCleanup === cleanup) activeCleanup = null;
	};

	const timer = setTimeout(cleanup, durationMs + 50);
	target.addEventListener('blur', cleanup, { once: true });
	target.addEventListener('animationend', cleanup, { once: true });
	target.addEventListener('animationcancel', cleanup, { once: true });
	activeCleanup = cleanup;
}

/**
 * Wraps a primitive's `onCloseAutoFocus` callback so that after focus lands on the
 * return target (whether chosen by the primitive or the caller's handler), a keyboard
 * dismissal marks that target without moving focus a second time.
 */
export function onCloseFocusLanding(userHandler?: (event: Event) => void): (event: Event) => void {
	installInputModality();
	return (event: Event) => {
		const fromKeyboard = modality === 'keyboard';
		userHandler?.(event);
		if (!fromKeyboard || typeof requestAnimationFrame !== 'function') return;
		requestAnimationFrame(() => {
			const active = document.activeElement;
			if (!(active instanceof HTMLElement) || active === document.body || !active.isConnected) {
				return;
			}
			markFocusLanding(active, { keyboard: true });
		});
	};
}
