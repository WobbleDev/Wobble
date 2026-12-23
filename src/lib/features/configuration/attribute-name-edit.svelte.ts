import { tick } from 'svelte';
import type { AttributeDraft } from './attribute-draft.ts';
import { getAttributeNameError } from './attribute-validation.ts';

type Host = {
	attribute: AttributeDraft;
	allAttributes: readonly AttributeDraft[];
	focusButton: () => void;
};

export function createAttributeNameEdit(host: Host) {
	let editingName = $state(false);
	let nameDraft = $state('');
	let nameError = $state('');

	function startNameEdit() {
		nameDraft = host.attribute.name;
		nameError = '';
		editingName = true;
	}

	function commitNameEdit(restoreFocus = false) {
		if (!editingName) return;
		const nextName = nameDraft.trim();
		nameError = getAttributeNameError(nextName, host.allAttributes, host.attribute.id);
		if (nameError) return;
		host.attribute.name = nextName;
		editingName = false;
		if (restoreFocus) void tick().then(host.focusButton);
	}

	function cancelNameEdit() {
		nameDraft = host.attribute.name;
		nameError = '';
		editingName = false;
		void tick().then(host.focusButton);
	}

	function keydown(event: Pick<KeyboardEvent, 'key' | 'preventDefault' | 'stopPropagation'>) {
		if (event.key === 'Enter') {
			event.preventDefault();
			commitNameEdit(true);
		} else if (event.key === 'Escape') {
			event.preventDefault();
			event.stopPropagation();
			cancelNameEdit();
		}
	}

	return {
		get editing() {
			return editingName;
		},
		get draft() {
			return nameDraft;
		},
		set draft(value: string) {
			nameDraft = value;
		},
		get error() {
			return nameError;
		},
		start: startNameEdit,
		input() {
			nameError = getAttributeNameError(nameDraft, host.allAttributes, host.attribute.id);
		},
		keydown,
		blur: () => commitNameEdit()
	};
}
