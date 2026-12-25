import type { Page } from '@playwright/test';
import { onCall } from './calls.ts';

/** Replays saved appearance reads without writing installation-wide settings. */
export async function replayMappingSettings(page: Page, read: () => unknown): Promise<void> {
	await onCall(page, 'readSettings', (route) =>
		route.fulfill({ json: { value: read(), edit: null } })
	);
}
