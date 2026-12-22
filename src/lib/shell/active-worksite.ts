import { goto, invalidateAll } from '$app/navigation';
import { page } from '$app/state';
import {
	readStoredActiveWorksiteId,
	storeActiveWorksiteId
} from '#lib/client/active-worksite-storage.ts';
import { getWorksiteDataset } from '#lib/client/dataset-api.ts';
import { chooseWorksite } from '#lib/client/worksite-api.ts';
import { createActiveWorksite } from '#lib/shared/app/active-worksite.ts';

/** This window's Active Worksite. The root layout loads through it and the shell shares it. */
export const activeWorksite = createActiveWorksite({
	remembered: readStoredActiveWorksiteId,
	remember: storeActiveWorksiteId,
	choose: chooseWorksite,
	read: getWorksiteDataset,
	// eslint-disable-next-line svelte/no-navigation-without-resolve -- callers pass a resolved address
	show: (href) => (href === undefined ? invalidateAll() : goto(href, { invalidateAll: true })),
	isShown: (snapshot) => page.data.workers === snapshot.workers
});
