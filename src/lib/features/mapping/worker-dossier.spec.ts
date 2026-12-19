// @module-tag mapping
import { afterEach, expect, it, vi } from 'vitest';
import { createDossierScroll } from './worker-dossier.svelte.ts';

afterEach(() => vi.unstubAllGlobals());

it('counts only the relationships still below the dossier and resets on the next Worker', () => {
	let worker = 'a';
	const preview = vi.fn();
	const viewport = Object.assign(new EventTarget(), {
		scrollTop: 30,
		getBoundingClientRect: () => ({ bottom: 180 })
	});
	const rows = [156, 180, 204, 228].map((bottom) => ({
		getBoundingClientRect: () => ({ bottom: bottom - viewport.scrollTop })
	}));
	const list = { children: rows };
	class Observer {
		observe() {}
		disconnect() {}
	}
	vi.stubGlobal('ResizeObserver', Observer);
	vi.stubGlobal('MutationObserver', Observer);
	const dossier = createDossierScroll({
		workerId: () => worker,
		viewport: () => viewport as unknown as HTMLElement,
		list: () => list as unknown as HTMLElement,
		preview
	});
	let detach = dossier.attach();
	try {
		expect(viewport.scrollTop).toBe(0);
		expect(dossier.hidden).toBe(2);
		viewport.scrollTop = 40;
		viewport.dispatchEvent(new Event('scroll'));
		expect(dossier.hidden).toBe(1);
		viewport.scrollTop = 48;
		viewport.dispatchEvent(new Event('scroll'));
		expect(dossier.hidden).toBe(0);
		detach?.();
		worker = 'b';
		detach = dossier.attach();
		expect(dossier.hidden).toBe(2);
		expect(viewport.scrollTop).toBe(0);
		expect(preview).toHaveBeenCalledWith('');
	} finally {
		detach?.();
	}
});
