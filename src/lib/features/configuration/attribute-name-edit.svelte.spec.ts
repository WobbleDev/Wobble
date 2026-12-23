import { tick } from 'svelte';
import { describe, expect, it, vi } from 'vitest';
import { createAttribute } from './attribute-draft.ts';
import { createAttributeNameEdit } from './attribute-name-edit.svelte.ts';

function setup() {
	const attribute = createAttribute('location', 'Location', 'category');
	const focusButton = vi.fn();
	const edit = createAttributeNameEdit({
		attribute,
		allAttributes: [attribute, createAttribute('crew', 'Crew', 'tag')],
		focusButton
	});
	return { edit, attribute, focusButton };
}

function keyEvent(key: string) {
	return { key, preventDefault: vi.fn(), stopPropagation: vi.fn() };
}

describe('createAttributeNameEdit', () => {
	it('starts with the current Attribute name and no error', () => {
		const { edit, attribute } = setup();
		expect(edit.editing).toBe(false);
		attribute.name = 'Site';
		edit.start();
		expect(edit.editing).toBe(true);
		expect(edit.draft).toBe('Site');
		expect(edit.error).toBe('');
	});

	it('saves the trimmed name on Enter and restores focus after the button returns', async () => {
		const { edit, attribute, focusButton } = setup();
		edit.start();
		edit.draft = '  Site  ';
		const enter = keyEvent('Enter');
		edit.keydown(enter);
		expect(enter.preventDefault).toHaveBeenCalledOnce();
		expect(enter.stopPropagation).not.toHaveBeenCalled();
		expect(attribute.name).toBe('Site');
		expect(edit.editing).toBe(false);
		expect(focusButton).not.toHaveBeenCalled();
		await tick();
		expect(focusButton).toHaveBeenCalledOnce();
	});

	it('saves on blur without taking focus back', async () => {
		const { edit, attribute, focusButton } = setup();
		edit.start();
		edit.draft = '  Site  ';
		edit.blur();
		expect(attribute.name).toBe('Site');
		expect(edit.editing).toBe(false);
		await tick();
		expect(focusButton).not.toHaveBeenCalled();
	});

	it('keeps a rejected name open and clears the error when corrected', async () => {
		const { edit, attribute, focusButton } = setup();
		edit.start();
		edit.draft = ' crew ';
		edit.keydown(keyEvent('Enter'));
		expect(edit.error).toBe('An attribute with this name already exists.');
		expect(edit.draft).toBe(' crew ');
		expect(edit.editing).toBe(true);
		expect(attribute.name).toBe('Location');
		await tick();
		expect(focusButton).not.toHaveBeenCalled();
		edit.draft = 'Location';
		edit.input();
		expect(edit.error).toBe('');
	});

	it('cancels on Escape and ignores a later blur', async () => {
		const { edit, attribute, focusButton } = setup();
		edit.start();
		edit.draft = 'Site';
		const escape = keyEvent('Escape');
		edit.keydown(escape);
		expect(escape.preventDefault).toHaveBeenCalledOnce();
		expect(escape.stopPropagation).toHaveBeenCalledOnce();
		expect(edit.editing).toBe(false);
		expect(edit.draft).toBe('Location');
		expect(attribute.name).toBe('Location');
		// A late blur must not overwrite a newer name with the reset draft.
		attribute.name = 'Region';
		edit.blur();
		expect(attribute.name).toBe('Region');
		await tick();
		expect(focusButton).toHaveBeenCalledOnce();
	});
});
