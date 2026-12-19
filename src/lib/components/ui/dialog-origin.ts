/**
 * Keep the tiny opening scale anchored to the invoking control. Bits moves
 * focus inside after mount. A programmatic dialog keeps the centre origin.
 */
export function dialogOrigin(dialog: HTMLElement) {
	const trigger = document.activeElement;
	if (!(trigger instanceof HTMLElement) || trigger === document.body || dialog.contains(trigger))
		return;
	const rect = trigger.getBoundingClientRect();
	if (!rect.width || !rect.height) return;
	const x = ((rect.left + rect.width / 2) / window.innerWidth) * 100;
	const y = ((rect.top + rect.height / 2) / window.innerHeight) * 100;
	dialog.style.transformOrigin = `${x}% ${y}%`;
}
