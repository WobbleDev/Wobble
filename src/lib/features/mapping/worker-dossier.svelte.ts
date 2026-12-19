type Host = {
	workerId: () => string;
	viewport: () => HTMLElement | undefined;
	list: () => HTMLElement | undefined;
	preview: (id: string) => void;
};

/** The record has one scrollport. Count only Relationships below its lower edge. */
export function createDossierScroll(host: Host) {
	let hidden = $state(0);
	/** Rebind after a selection change, once the new rows are in the DOM. */
	function attach() {
		void host.workerId();
		const viewport = host.viewport();
		const list = host.list();
		if (viewport) viewport.scrollTop = 0;
		if (!viewport || !list) {
			hidden = 0;
			return;
		}
		function measure() {
			if (!viewport || !list) return;
			const bottom = viewport.getBoundingClientRect().bottom + 0.5;
			// Ordered rows. Find the first clipped row without a layout read per neighbour.
			let low = 0;
			let high = list.children.length;
			while (low < high) {
				const mid = (low + high) >>> 1;
				if (list.children[mid].getBoundingClientRect().bottom <= bottom) low = mid + 1;
				else high = mid;
			}
			hidden = list.children.length - low;
		}
		const observer = new ResizeObserver(measure);
		observer.observe(viewport);
		observer.observe(list);
		const changes = new MutationObserver(measure);
		changes.observe(viewport, { childList: true, characterData: true, subtree: true });
		viewport.addEventListener('scroll', measure, { passive: true });
		measure();
		return () => {
			viewport.removeEventListener('scroll', measure);
			observer.disconnect();
			changes.disconnect();
			host.preview('');
		};
	}
	return {
		attach,
		get hidden() {
			return hidden;
		}
	};
}
