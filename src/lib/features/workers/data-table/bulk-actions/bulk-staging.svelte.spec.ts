import { describe, expect, it } from 'vitest';
import { attributeDefinition, worker } from '#lib/testing/builders.ts';
import { createBulkStaging, MIXED } from './bulk-staging.svelte.ts';

const spanish = { id: 'es', name: 'Spanish' };
const department = attributeDefinition({
	answers: [
		{ id: 'front', value: 'Front' },
		{ id: 'back', value: 'Back' }
	]
});
const shifts = attributeDefinition({
	id: 'shifts',
	name: 'Shifts',
	kind: 'tag',
	answers: [
		{ id: 'day', value: 'Day' },
		{ id: 'night', value: 'Night' }
	]
});

function setup() {
	const first = worker({
		id: 'a',
		languages: ['es'],
		attributes: { department: 'front', shifts: ['day'] }
	});
	const second = worker({ id: 'b', attributes: { department: 'front', shifts: ['day'] } });
	const selected = [first, second];
	const host = {
		selected: () => selected,
		attributes: () => [department, shifts]
	};
	return { staging: createBulkStaging(host), first, second, selected };
}

describe('createBulkStaging', () => {
	it('cycles a mixed Language through add, remove and no change', () => {
		const { staging } = setup();
		expect(staging.choice).toBeNull();
		staging.chooseLanguage(spanish);
		expect(staging.choice).toMatchObject({ kind: 'language', language: spanish, action: 'add' });
		staging.chooseLanguage(spanish);
		expect(staging.choice).toMatchObject({ action: 'remove' });
		staging.chooseLanguage(spanish);
		expect(staging.choice).toBeNull();
	});

	it('replaces a Language with a tag, then a Category answer, and clears the choice', () => {
		const { staging } = setup();
		staging.chooseLanguage(spanish);
		staging.chooseTag(shifts, 'day');
		expect(staging.choice).toMatchObject({
			kind: 'tag',
			attribute: shifts,
			answerId: 'day',
			action: 'remove'
		});
		staging.chooseCategory(department, 'back');
		expect(staging.choice).toMatchObject({
			kind: 'category',
			attribute: department,
			answerId: 'back'
		});
		expect(staging.isStale).toBe(false);
		staging.clear();
		expect(staging.choice).toBeNull();
		expect(staging.isStale).toBe(false);
	});

	it('stages another answer of the same tag afresh', () => {
		const { staging, first, second } = setup();
		first.attributes.shifts = [];
		second.attributes.shifts = [];
		staging.chooseTag(shifts, 'day');
		staging.chooseTag(shifts, 'night');
		expect(staging.choice).toMatchObject({ kind: 'tag', answerId: 'night', action: 'add' });
	});

	it('allows None, ignores the mixed sentinel and clears a shared Category answer', () => {
		const { staging } = setup();
		staging.chooseCategory(department, '');
		staging.chooseCategory(department, MIXED);
		expect(staging.choice).toMatchObject({ kind: 'category', answerId: '' });
		staging.chooseCategory(department, 'front');
		expect(staging.choice).toBeNull();
	});

	it('goes stale when a selected Worker is replaced even with the same values', () => {
		const { staging, selected, second } = setup();
		staging.chooseLanguage(spanish);
		expect(staging.isStale).toBe(false);
		selected[1] = worker({ ...second, id: 'c' });
		expect(staging.isStale).toBe(true);
	});

	it('tracks only the chosen Language on the same selection', () => {
		const { staging, second } = setup();
		staging.chooseLanguage(spanish);
		second.languages.push('fr');
		expect(staging.isStale).toBe(false);
		second.languages.push('es');
		expect(staging.isStale).toBe(true);
	});

	it('goes stale when another answer of the same tag changes', () => {
		const { staging, first } = setup();
		staging.chooseTag(shifts, 'day');
		expect(staging.isStale).toBe(false);
		first.attributes.shifts = ['day', 'night'];
		expect(staging.isStale).toBe(true);
	});

	it('goes stale when a selected Worker changes Category answer', () => {
		const { staging, first } = setup();
		staging.chooseCategory(department, 'back');
		expect(staging.isStale).toBe(false);
		first.attributes.department = 'back';
		expect(staging.isStale).toBe(true);
	});
});
