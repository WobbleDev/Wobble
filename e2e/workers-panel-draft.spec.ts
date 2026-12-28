import { randomUUID } from 'node:crypto';
import { expect, test } from './fixtures.ts';
import type { APIRequestContext, Page } from '@playwright/test';
import { answerId, wireDefinitions } from './answer-wire.ts';
import { call, onCall, waitForCall } from './calls.ts';

/**
 * Ticket 23 — the record panel's unsaved typing survives a quit (ADR-0023).
 *
 * Typing into an open editor is autosaved to the core about a second after the
 * last keystroke, reopens that editor after a reload, and is forgotten once the
 * work lands or the organizer discards it. The Worker dialog no longer keeps a
 * draft, so the panel is the only writer of this key.
 */

test.use({ viewport: { width: 1440, height: 900 } });

/** The id of the imported Worker with this name. */
async function workerId(request: APIRequestContext, name: string): Promise<string> {
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: { id: string; name: string }[];
	};
	const worker = body.workers.find((candidate) => candidate.name === name);
	if (!worker) throw new Error(`No Worker named ${name}.`);
	return worker.id;
}

const row = (page: Page, name: string) => page.getByRole('row', { name: new RegExp(name) });
/** The Attribute editor popover, wherever it opens inside the panel or sheet. */
const editor = (page: Page) => page.locator('[data-overlay-kind="popover"]');
/** Email and Phone edit in place inside the panel (or sheet), not in a popover. */
const inlineField = (page: Page) => page.getByTestId('record-panel');

const select = (page: Page, name: string) =>
	row(page, name)
		.getByRole('gridcell', { name: `Name for ${name}: ${name}`, exact: true })
		// The grid role is off below the desktop rail, leaving plain cells.
		.or(row(page, name).getByRole('cell', { name: `Show details for ${name}`, exact: true }))
		.click();
const panel = (page: Page, name: string) =>
	page.getByRole('complementary', { name: `Worker details: ${name}` });
const storedDraft = async (request: APIRequestContext, id: string) =>
	((await (await call(request, 'readDraft', undefined, { id })).json()) as { draft: unknown })
		.draft;

/** The Workers, with their stored attributes, as the record row reads them. */
async function storedWorkers(request: APIRequestContext): Promise<
	{
		id: string;
		name: string;
		attributes: Record<string, string | string[]>;
	}[]
> {
	const body = (await (await call(request, 'loadDataset')).json()) as {
		workers: { id: string; name: string; attributes: Record<string, string | string[]> }[];
	};
	return body.workers;
}

/** The two Workers these tests work with, and their ids. */
async function seed(request: APIRequestContext): Promise<{ draftKeeper: string; other: string }> {
	await call(request, 'importWorkers', [{ name: 'Draft Keeper' }, { name: 'Other Worker' }]);

	return {
		draftKeeper: await workerId(request, 'Draft Keeper'),
		other: await workerId(request, 'Other Worker')
	};
}

async function openWorkers(page: Page) {
	await page.goto('/workers');
	await expect(row(page, 'Draft Keeper')).toBeVisible();
}

/** Selects Draft Keeper and leaves a typed Email open in the panel, uncommitted. */
async function typeEmail(page: Page, email: string) {
	await select(page, 'Draft Keeper');
	const keeper = panel(page, 'Draft Keeper');
	await keeper.getByRole('button', { name: 'Edit email' }).click();
	// A test that passes on retry leaves no trace behind, so say what the panel showed (#422).
	await inlineField(page)
		.getByLabel('Email', { exact: true })
		.fill(email, { timeout: 20_000 })
		.catch(async (error: unknown) => {
			const shown = await page
				.getByTestId('record-panel')
				.ariaSnapshot({ timeout: 2000 })
				.catch(() => '(no record panel)');
			console.log(`typeEmail found no Email field. The panel showed:\n${shown}`);
			throw error;
		});
}

/** The autosave writes about a second after the last keystroke; wait for the write itself. */
async function waitForDraft(request: APIRequestContext, id: string) {
	await expect.poll(() => storedDraft(request, id)).not.toBeNull();
}

test('typed Email survives a reload and reopens with the message', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await typeEmail(page, 'draft@example.test');
	await waitForDraft(request, draftKeeper);
	await page.reload();
	await select(page, 'Draft Keeper');

	// The record shows at once; the stored draft arrives a moment later and reopens the editor.
	await expect(page.getByTestId('restored-draft')).toContainText('Restored unsaved changes from');
	await expect(inlineField(page).getByLabel('Email', { exact: true })).toHaveValue(
		'draft@example.test'
	);
});

/** A Worksite with both ordinary Attribute kinds, and one Worker holding several values. */
async function seedAttributes(request: APIRequestContext) {
	const departmentId = randomUUID();
	const shiftsId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{
				id: departmentId,
				name: 'Department',
				kind: 'category',
				options: ['Front of House', 'Back of House']
			},
			{ id: shiftsId, name: 'Shifts', kind: 'tag', options: ['Dinner', 'Brunch'] }
		])
	);
	expect(configured.status(), await configured.text()).toBe(200);

	const created = await call(request, 'importWorkers', [
		{ name: 'Draft Keeper' },
		{ name: 'Other Worker' },
		{ name: 'No Values' }
	]);
	expect(created.ok(), await created.text()).toBeTruthy();
	const draftKeeper = await workerId(request, 'Draft Keeper');
	const other = await workerId(request, 'Other Worker');
	const empty = await workerId(request, 'No Values');

	const held = await call(
		request,
		'editWorker',
		{
			attributeId: departmentId,
			value: answerId(departmentId, 'Front of House')
		},
		{ id: draftKeeper }
	);
	expect(held.ok(), await held.text()).toBeTruthy();
	const several = await call(
		request,
		'editWorker',
		{
			attributeId: shiftsId,
			value: [answerId(shiftsId, 'Dinner'), answerId(shiftsId, 'Brunch')]
		},
		{ id: draftKeeper }
	);
	expect(several.ok(), await several.text()).toBeTruthy();

	return { draftKeeper, other, empty, departmentId, shiftsId };
}

test('an ordinary Email draft carries every Attribute, including several and none', async ({
	page,
	request
}) => {
	const { draftKeeper, departmentId, shiftsId } = await seedAttributes(request);
	const before = await storedWorkers(request);
	await openWorkers(page);

	const saved = waitForCall(page, 'saveDraft');
	await typeEmail(page, 'ordinary-draft@example.test');
	expect((await saved).status()).toBe(200);

	const draft = (await storedDraft(request, draftKeeper)) as {
		update: { email: string; attributes: Record<string, string | string[]> };
		base: { email: string; attributes: Record<string, string | string[]> };
	};
	const keeper = before.find((worker) => worker.id === draftKeeper)!;
	// Both halves of the draft carry every configured Attribute, held or not.
	expect(draft.update.email).toBe('ordinary-draft@example.test');
	expect(draft.update.attributes).toEqual(keeper.attributes);
	expect(draft.base.email).toBe('');
	expect(draft.base.attributes).toEqual(keeper.attributes);
	expect(Object.keys(draft.update.attributes).sort()).toEqual([departmentId, shiftsId].sort());

	// The recovered record shows the personal edit and both Attribute readings, and
	// writing nothing back leaves the saved values where they were.
	await page.reload();
	await select(page, 'Draft Keeper');
	await expect(page.getByTestId('restored-draft')).toBeVisible();
	const panel = page.getByRole('complementary', { name: 'Worker details: Draft Keeper' });
	await expect(inlineField(page).getByLabel('Email', { exact: true })).toHaveValue(
		'ordinary-draft@example.test'
	);
	const attributes = panel.locator('section[aria-labelledby="record-attributes"]');
	const department = attributes.locator('dl > div').filter({ hasText: 'Department' });
	const shifts = attributes.locator('dl > div').filter({ hasText: 'Shifts' });
	await expect(department.locator('dd')).toContainText('Front of House');
	await expect(shifts.locator('dd')).toContainText('Dinner, Brunch');

	expect(await storedWorkers(request)).toEqual(before);
});

test('a recovered Attribute edit reopens with the draft choice and can be saved or left alone', async ({
	page,
	request
}) => {
	const { draftKeeper, departmentId } = await seedAttributes(request);
	await openWorkers(page);

	// An open Single-Select editor is unsaved input: the panel stores its choice.
	await select(page, 'Draft Keeper');
	const panel = page.getByRole('complementary', { name: 'Worker details: Draft Keeper' });
	const department = () =>
		panel
			.locator('section[aria-labelledby="record-attributes"] dl > div')
			.filter({ hasText: 'Department' });
	await department().getByRole('button', { name: 'Edit Department', exact: true }).click();
	await editor(page).getByRole('radio', { name: 'Back of House' }).check();
	await waitForDraft(request, draftKeeper);
	const draft = (await storedDraft(request, draftKeeper)) as {
		update: { attributes: Record<string, string | string[]> };
	};

	// Reload: the editor reopens with the stored choice, without seizing focus.
	await page.reload();
	await select(page, 'Draft Keeper');
	await expect(page.getByTestId('restored-draft')).toBeVisible();
	const restored = editor(page).getByRole('radio', { name: 'Back of House' });
	expect(answerId(departmentId, 'Back of House')).toBe(draft.update.attributes[departmentId]);
	await expect(restored).toBeChecked();
	await expect(restored).not.toBeFocused();
	await editor(page).getByRole('button', { name: 'Save', exact: true }).click();

	await expect(page.getByTestId('status-line')).toContainText("Saved Draft Keeper's Department");
	await expect(department().locator('dd')).toContainText('Back of House');
	await expect.poll(() => storedDraft(request, draftKeeper)).toBeNull();
	const after = await storedWorkers(request);
	expect(after.find((worker) => worker.id === draftKeeper)?.attributes[departmentId]).toBe(
		answerId(departmentId, 'Back of House')
	);
});

test('a draft that omits a configured Attribute is refused rather than clearing it', async ({
	request
}) => {
	const { draftKeeper, departmentId } = await seedAttributes(request);
	const before = await storedWorkers(request);
	const keeper = before.find((worker) => worker.id === draftKeeper)!;

	// An older snapshot that predates an Attribute cannot be stored at v22: the core
	// refuses it, so recovering one cannot clear the saved value behind the draft.
	const update = {
		name: 'Draft Keeper',
		email: '',
		phone: '',
		assessment: 'Unassessed',
		attributes: { [departmentId]: keeper.attributes[departmentId] },
		agitations: [],
		languages: [],
		relationships: [],
		notes: []
	};
	const refused = await call(
		request,
		'saveDraft',
		{ update, pendingNote: { text: '' }, base: null },
		{ id: draftKeeper }
	);
	expect(refused.status()).toBe(400);
	expect(await refused.text()).toContain('valid Worker draft');

	expect(await storedDraft(request, draftKeeper)).toBeNull();
	expect(await storedWorkers(request)).toEqual(before);
});

test('a typed Note survives a reload', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await select(page, 'Draft Keeper');
	const keeper = panel(page, 'Draft Keeper');
	await keeper.getByRole('textbox', { name: 'Note' }).fill('Half a note');

	await waitForDraft(request, draftKeeper);
	await page.reload();
	await select(page, 'Draft Keeper');

	const reopened = panel(page, 'Draft Keeper');
	await expect(reopened.getByRole('textbox', { name: 'Note' })).toHaveValue('Half a note');
});

test('committing the restored edit deletes the draft', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await typeEmail(page, 'draft@example.test');
	await waitForDraft(request, draftKeeper);
	await page.reload();
	await select(page, 'Draft Keeper');

	await expect(page.getByTestId('restored-draft')).toBeVisible();
	await expect(inlineField(page).getByLabel('Email', { exact: true })).toHaveValue(
		'draft@example.test'
	);
	await inlineField(page).getByLabel('Email', { exact: true }).press('Enter');

	await expect(page.getByTestId('status-line')).toContainText("Saved Draft Keeper's Email");
	await expect.poll(() => storedDraft(request, draftKeeper)).toBeNull();

	await page.reload();
	await select(page, 'Draft Keeper');
	await expect(page.getByTestId('restored-draft')).toHaveCount(0);
});

test('selecting and leaving a Worker without typing writes no draft', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await page.clock.install();
	await openWorkers(page);

	await select(page, 'Draft Keeper');
	await select(page, 'Other Worker');
	// A negative wait: sit past the autosave window to prove no draft appears.
	await page.clock.fastForward(1500);

	expect(await storedDraft(request, draftKeeper)).toBeNull();
});

test('Discard them forgets the draft and closes the editor', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await typeEmail(page, 'draft@example.test');
	await waitForDraft(request, draftKeeper);
	await page.reload();
	await select(page, 'Draft Keeper');

	const keeper = panel(page, 'Draft Keeper');
	await expect(page.getByTestId('restored-draft')).toContainText('Restored unsaved changes from');
	await page.getByTestId('restored-draft').getByRole('button', { name: 'Discard them' }).click();

	await expect(page.getByTestId('restored-draft')).toHaveCount(0);
	// The closed field is still labelled "Edit email", and getByLabel matches
	// substrings, so the input itself is what proves the editor is closed.
	await expect(keeper.getByRole('textbox', { name: 'Email' })).toHaveCount(0);
	await expect.poll(() => storedDraft(request, draftKeeper)).toBeNull();

	const stored = (await (await call(request, 'loadDataset')).json()) as {
		workers: { id: string; email: string }[];
	};
	expect(stored.workers.find((candidate) => candidate.id === draftKeeper)?.email).toBe('');
});

test('a slow discard closes its own editor and leaves the next Worker’s typing alone', async ({
	page,
	request
}) => {
	const { draftKeeper, other } = await seed(request);
	await openWorkers(page);
	await typeEmail(page, 'draft@example.test');
	await waitForDraft(request, draftKeeper);
	await page.reload();
	await select(page, 'Draft Keeper');
	await expect(page.getByTestId('restored-draft')).toBeVisible();

	let release = () => {};
	const gate = new Promise<void>((resolve) => {
		release = resolve;
	});
	await onCall(
		page,
		'deleteDraft',
		async (route) => {
			await gate;
			await route.continue();
		},
		draftKeeper
	);
	try {
		await page.getByRole('button', { name: 'Discard them' }).click();
		await expect(inlineField(page).getByRole('textbox', { name: 'Email' })).toHaveCount(0);

		await select(page, 'Other Worker');
		await panel(page, 'Other Worker').getByRole('button', { name: 'Edit email' }).click();
		await inlineField(page).getByLabel('Email', { exact: true }).fill('new@example.test');
	} finally {
		release();
	}

	await expect.poll(() => storedDraft(request, draftKeeper)).toBeNull();
	await waitForDraft(request, other);
	await expect(inlineField(page).getByLabel('Email', { exact: true })).toHaveValue(
		'new@example.test'
	);
});

test('canceling a field while its save reply is pending leaves no draft on reload', async ({
	page,
	request
}) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);
	let release = () => {};
	const gate = new Promise<void>((resolve) => {
		release = resolve;
	});
	await onCall(
		page,
		'saveDraft',
		async (route) => {
			const response = await route.fetch();
			await gate;
			await route.fulfill({ response });
		},
		draftKeeper
	);
	try {
		await typeEmail(page, 'canceled@example.test');
		// The core has accepted the draft but the panel has yet to hear about it.
		await waitForDraft(request, draftKeeper);
		const field = inlineField(page).getByRole('textbox', { name: 'Email' });
		await field.press('Escape');
		await expect(field).toHaveCount(0);
	} finally {
		release();
	}
	await expect.poll(() => storedDraft(request, draftKeeper)).toBeNull();
	await expect(page.getByTestId('draft-status')).toHaveCount(0);
	await page.reload();
	await select(page, 'Draft Keeper');
	await expect(
		panel(page, 'Draft Keeper').getByRole('button', { name: 'Edit email' })
	).toBeVisible();
});

test('hiding the page stores a pending draft before the autosave timer fires', async ({
	page,
	request
}) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await typeEmail(page, 'hidden@example.test');
	await page.evaluate(() => {
		Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => 'hidden' });
		document.dispatchEvent(new Event('visibilitychange'));
	});

	await expect.poll(() => storedDraft(request, draftKeeper), { timeout: 800 }).not.toBeNull();
});

test('leaving the Workers page within the autosave window still stores the draft', async ({
	page,
	request
}) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);

	await typeEmail(page, 'leaving@example.test');

	// Pressing the link also saves the Email to the Worker. If that save returns before the panel
	// is gone, nothing is left unsaved and no draft is written, so it is held until the draft is seen.
	let release = () => {};
	const held = new Promise<void>((resolve) => (release = resolve));
	await onCall(page, 'editWorker', async (route) => {
		await held;
		await route.continue();
	});
	try {
		await page.getByRole('link', { name: 'Overview' }).first().click();
		// Leaving cancels the autosave timer, so the save made on the way out stores this.
		await waitForDraft(request, draftKeeper);
	} finally {
		release();
	}
});

test('typing before the stored draft is read is kept on leaving by the keyboard', async ({
	page,
	request
}) => {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);
	let release = () => {};
	const held = new Promise<void>((resolve) => (release = resolve));
	await onCall(page, 'readDraft', async (route) => {
		await held;
		await route.continue();
	});

	await typeEmail(page, 'early@example.test');
	await page.getByRole('link', { name: 'Overview' }).first().press('Enter');
	await expect(row(page, 'Draft Keeper')).toHaveCount(0);
	release();

	await waitForDraft(request, draftKeeper);
	const draft = (await storedDraft(request, draftKeeper)) as { update: { email: string } };
	expect(draft.update.email).toBe('early@example.test');
});

test('a draft the core refuses is not reported as stored', async ({ page, request }) => {
	const { draftKeeper } = await seed(request);
	await onCall(page, 'saveDraft', (route) =>
		route.fulfill({ status: 200, json: { code: 'unexpected', message: 'locked' } })
	);
	await openWorkers(page);

	await typeEmail(page, 'refused@example.test');

	await expect(page.getByTestId('draft-status')).toHaveText(
		'Draft not saved. Your changes are still open here.'
	);
	expect(await storedDraft(request, draftKeeper)).toBeNull();
});

/** Holds the first draft PUT before it reaches the core, which then handles it late (#554). */
async function holdFirstDraftSave(page: Page, id: string) {
	let release = () => {};
	const held = new Promise<void>((resolve) => (release = resolve));
	let reached = () => {};
	const sent = new Promise<void>((resolve) => (reached = resolve));
	let handled = () => {};
	const landed = new Promise<void>((resolve) => (handled = resolve));
	let holding = false;
	await onCall(
		page,
		'saveDraft',
		async (route) => {
			if (holding) return route.fallback();
			holding = true;
			reached();
			await held;
			await route.fulfill({ response: await route.fetch() });
			handled();
		},
		id
	);
	return { sent, landed, release };
}

/** An Email draft save held while the Email itself saves; then Phone half typed on a second visit. */
async function typeAcrossAHeldSave(page: Page, request: APIRequestContext) {
	const { draftKeeper } = await seed(request);
	await openWorkers(page);
	const hold = await holdFirstDraftSave(page, draftKeeper);
	await typeEmail(page, 'keeper@example.test');
	await hold.sent;
	await select(page, 'Other Worker');
	await expect(page.getByTestId('status-line')).toContainText("Saved Draft Keeper's Email");
	await select(page, 'Draft Keeper');
	const keeper = panel(page, 'Draft Keeper');
	await expect(keeper).toBeVisible();
	// Past the settle delay, so the stored draft has been read before typing.
	await page.waitForTimeout(400);
	await keeper.getByRole('button', { name: 'Edit phone' }).click();
	await inlineField(page).getByRole('textbox', { name: 'Phone' }).fill('55501');
	await select(page, 'Other Worker');
	return { draftKeeper, hold };
}

const storedPhone = async (request: APIRequestContext, id: string) =>
	((await storedDraft(request, id)) as { update: { phone: string } } | null)?.update.phone ?? '';

test('an older draft save handled late does not overwrite newer typing', async ({
	page,
	request
}) => {
	const { draftKeeper, hold } = await typeAcrossAHeldSave(page, request);
	// Time for a second save to overtake the held one, were one sent.
	await page.waitForTimeout(500);
	hold.release();
	await hold.landed;

	await expect.poll(() => storedPhone(request, draftKeeper)).toContain('01');
	await page.waitForTimeout(500);
	expect(await storedPhone(request, draftKeeper)).toContain('01');
});

/** Quits, or closes the window, and puts "exited" in the title once the app would be gone. */
const end = (page: Page, way: string) =>
	page.evaluate((name) => {
		window.addEventListener('wobble:exit-requested', () => (document.title = 'exited'));
		window.dispatchEvent(new Event(`wobble:${name}-requested`));
	}, way);

for (const way of ['quit', 'close']) {
	test(`a ${way} waits for the draft write still queued`, async ({ page, request }) => {
		const { draftKeeper, hold } = await typeAcrossAHeldSave(page, request);
		await end(page, way);
		await page.waitForTimeout(500);
		expect(await page.title()).not.toBe('exited');
		hold.release();

		await expect(page).toHaveTitle('exited');
		expect(await storedPhone(request, draftKeeper)).toContain('01');
	});

	test(`a ${way} stores what was typed just before it`, async ({ page, request }) => {
		const { draftKeeper } = await seed(request);
		await openWorkers(page);
		await typeEmail(page, 'last@example.test');
		await end(page, way);

		await expect(page).toHaveTitle('exited');
		const draft = (await storedDraft(request, draftKeeper)) as { update: { email: string } } | null;
		expect(draft?.update.email).toBe('last@example.test');
	});
}
