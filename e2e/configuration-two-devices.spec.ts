import type { APIRequestContext, Page } from '@playwright/test';
import { call, type CallName } from './calls.ts';
import { answerRow, saveAll } from './configuration-outline.ts';
import { expect, test } from './fixtures.ts';
import { openConfiguration } from './pages.ts';

/**
 * Configuration open on this device while another device changes the same lists. A call made
 * here stands for the other device; `arrive` is Sync telling the page.
 */

const SAVE = { name: 'Save all', exact: true } as const;

const role = (name: string, options: object[]) => ({ id: 'role', name, kind: 'category', options });
const cook = { id: 'cook', value: 'Cook' };
const driver = { id: 'driver', value: 'Driver' };

type Stored = {
	worksite: { id: string };
	attributes: {
		name: string;
		options: { value: string; parentId?: string; abbreviation?: string }[];
	}[];
	agitations: { id: string; text: string }[];
	languages: { id: string; name: string }[];
};

async function stored(request: APIRequestContext): Promise<Stored> {
	return (await call(request, 'loadDataset')).json();
}

async function elsewhere(request: APIRequestContext, action: CallName, list: object[]) {
	const saved = await call(request, action, list);
	expect(saved.ok(), await saved.text()).toBeTruthy();
}

async function arrive(page: Page, request: APIRequestContext) {
	const { worksite } = await stored(request);
	await page.evaluate((worksiteId) => {
		window.dispatchEvent(new CustomEvent('wobble://sync-updated', { detail: { worksiteId } }));
	}, worksite.id);
}

async function openBox(page: Page, kind: 'an agitation' | 'a language') {
	const box = page.getByRole('textbox', { name: `Add ${kind}` });
	if (!(await box.isVisible()))
		await page.getByRole('button', { name: `Add ${kind}`, exact: true }).click();
	return box;
}

async function add(page: Page, kind: 'an agitation' | 'a language', text: string) {
	const box = await openBox(page, kind);
	await box.fill(text);
	await box.press('Enter');
	await expect(page.getByText(text, { exact: true })).toBeVisible();
}

async function renameChip(page: Page, from: string, to: string) {
	await page
		.getByRole('button', { name: `Edit ${from}`, exact: true })
		.first()
		.click();
	const box = page.getByRole('textbox', { name: `Rename ${from}` });
	await box.fill(to);
	await box.press('Enter');
}

test.beforeEach(async ({ page, request }) => {
	await elsewhere(request, 'saveAttributes', [role('Role', [cook, driver])]);
	await elsewhere(request, 'saveAgitations', [{ id: 'fees', text: 'Parking fees' }]);
	await elsewhere(request, 'saveLanguages', [{ id: 'fr', name: 'French' }]);
	await page.setViewportSize({ width: 1440, height: 900 });
	await openConfiguration(page);
});

test('a value that sorts first is saved once, and one that arrives is not an edit', async ({
	page,
	request
}) => {
	await add(page, 'an agitation', 'Break room');
	await add(page, 'a language', 'Arabic');
	await saveAll(page);
	await page.waitForTimeout(500);
	await expect(page.getByRole('button', SAVE)).toHaveCount(0);

	const { agitations, languages } = await stored(request);
	await elsewhere(request, 'saveAgitations', [...agitations, { id: 'air', text: 'Air quality' }]);
	await elsewhere(request, 'saveLanguages', [...languages, { id: 'am', name: 'Amharic' }]);
	await arrive(page, request);
	await expect(page.getByText('Air quality', { exact: true })).toBeVisible();
	await expect(page.getByText('Amharic', { exact: true })).toBeVisible();
	await expect(page.getByRole('button', SAVE)).toHaveCount(0);
});

test('a change this page never saw is refused, shown, and kept by the next Save', async ({
	page,
	request
}) => {
	await add(page, 'an agitation', 'Break room');
	await add(page, 'a language', 'Arabic');
	const detail = page.getByTestId('attribute-detail');
	await detail.getByRole('button', { name: 'Rename Role' }).click();
	await detail.getByRole('textbox', { name: 'Name' }).first().fill('Job');
	await page.keyboard.press('Enter');

	// Saved by the other device a moment ago; the page has not been told yet.
	await elsewhere(request, 'saveAttributes', [
		role('Role', [{ id: 'cook', value: 'Chef' }, driver])
	]);
	await elsewhere(request, 'saveAgitations', [{ id: 'fees', text: 'Parking costs' }]);
	await elsewhere(request, 'saveLanguages', [
		{ id: 'fr', name: 'French' },
		{ id: 'so', name: 'Somali' }
	]);
	await page.getByRole('button', SAVE).click();
	await expect(page.getByRole('alert')).toBeVisible();
	await expect(page.getByText('Chef', { exact: true })).toBeVisible();
	await expect(page.getByText('Parking costs', { exact: true })).toBeVisible();
	await expect(page.getByText('Somali', { exact: true })).toBeVisible();
	await expect(page.getByText('Break room', { exact: true })).toBeVisible();

	await saveAll(page);
	const after = await stored(request);
	expect(after.attributes.map(({ name }) => name)).toEqual(['Job']);
	expect(after.attributes[0].options.map(({ value }) => value)).toEqual(['Chef', 'Driver']);
	expect(after.agitations.map(({ text }) => text)).toEqual(['Break room', 'Parking costs']);
	expect(after.languages.map(({ name }) => name)).toEqual(['Arabic', 'French', 'Somali']);
});

test('two devices give two agitations the same name', async ({ page, request }) => {
	await elsewhere(request, 'saveAgitations', [
		{ id: 'fees', text: 'Parking fees' },
		{ id: 'breaks', text: 'Short breaks' }
	]);
	await arrive(page, request);
	await renameChip(page, 'Parking fees', 'Time off');
	await elsewhere(request, 'saveAgitations', [
		{ id: 'fees', text: 'Parking fees' },
		{ id: 'breaks', text: 'Time off' }
	]);
	await arrive(page, request);
	await expect(page.getByText('Time off', { exact: true })).toHaveCount(2);
	await page.getByRole('button', SAVE).click();
	await expect(page.getByRole('alert')).toContainText('Two agitations have the same text.');
	await renameChip(page, 'Time off', 'Time off work');
	await saveAll(page);
	expect((await stored(request)).agitations.map(({ text }) => text)).toEqual([
		'Time off',
		'Time off work'
	]);
});

test('a change that arrives while the person is typing does not disturb what they type', async ({
	page,
	request
}) => {
	const detail = page.getByTestId('attribute-detail');
	const box = await openBox(page, 'an agitation');
	await box.pressSequentially('Break ');
	await elsewhere(request, 'saveAgitations', [
		{ id: 'fees', text: 'Parking costs' },
		{ id: 'air', text: 'Air quality' }
	]);
	await arrive(page, request);
	await expect(page.getByText('Air quality', { exact: true })).toBeVisible();
	await expect(box).toBeFocused();
	await page.keyboard.type('room');
	await expect(box).toHaveValue('Break room');
	await box.press('Enter');

	// A name being typed, and a new value being typed, while the same Attribute changes.
	const value = detail.getByRole('textbox', { name: /^New value for/ });
	await value.pressSequentially('Clea');
	await elsewhere(request, 'saveAttributes', [
		role('Job', [{ id: 'cook', value: 'Chef' }, driver, { id: 'host', value: 'Host' }])
	]);
	await arrive(page, request);
	await expect(answerRow(page, 'Host')).toBeVisible();
	await expect(value).toBeFocused();
	await page.keyboard.type('ner');
	await value.press('Enter');
	await expect(answerRow(page, 'Cleaner')).toBeVisible();

	await detail.getByRole('button', { name: 'Rename Job' }).click();
	const name = detail.getByRole('textbox', { name: 'Name' }).first();
	await name.fill('Po');
	await elsewhere(request, 'saveAttributes', [
		role('Task', [{ id: 'cook', value: 'Baker' }, driver, { id: 'host', value: 'Host' }])
	]);
	await arrive(page, request);
	await expect(answerRow(page, 'Baker')).toBeVisible();
	await expect(name).toBeFocused();
	await page.keyboard.type('st');
	await page.keyboard.press('Enter');

	await saveAll(page);
	const after = await stored(request);
	expect(after.attributes[0].name).toBe('Post');
	expect(after.attributes[0].options.map(({ value }) => value).sort()).toEqual([
		'Baker',
		'Cleaner',
		'Driver',
		'Host'
	]);
	expect(after.agitations.map(({ text }) => text)).toEqual([
		'Air quality',
		'Break room',
		'Parking costs'
	]);
});
