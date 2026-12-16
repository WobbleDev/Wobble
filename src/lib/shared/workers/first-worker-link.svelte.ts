import { resolve } from '$app/paths';
import { withQuery } from '#lib/shared/app/navigation.ts';

/** Both empty views offer the same one-time request. The address holds no Worker data. */
export function firstWorkerHref() {
	return withQuery(resolve('/workers'), { add: 'first' });
}

type FirstWorkerHost = {
	replaceUrl: (edit: (params: URLSearchParams) => boolean) => boolean;
	emptyWorksite: () => boolean;
	requestNewWorker: () => void;
};

/** Consume even a stale request so Back and reload always return to the grid. */
export function createFirstWorkerLink(host: FirstWorkerHost) {
	return () => {
		const requested = host.replaceUrl((params) => {
			if (params.get('add') !== 'first') return false;
			params.delete('add');
			return true;
		});
		if (requested && host.emptyWorksite()) host.requestNewWorker();
	};
}
