/* A desktop app has no browser menu. Fields keep theirs (paste, spell check), and
   so does selected text in a selectable element, so Copy still works. */
export function suppressContextMenu(event: MouseEvent) {
	const target = event.target instanceof Element ? event.target : null;
	if (target?.closest('input, textarea, [contenteditable]')) return;
	const selection = window.getSelection();
	if (selection && !selection.isCollapsed && selection.toString().trim() !== '') {
		const anchor = selection.anchorNode;
		const element = anchor instanceof Element ? anchor : anchor?.parentElement;
		if (element?.closest('[data-selectable], .prose-value, [role="alert"]')) return;
	}
	event.preventDefault();
}
