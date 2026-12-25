import { afterEach, describe, expect, it, vi } from 'vitest';

// The only seam mocked is Svelte's onDestroy. The client encoding is real; the scripted
// fetch adapter answers it and records what the Rust core would receive.
// onDestroy needs a rendering component; the draft is built outside one here.
vi.mock('svelte', async (importOriginal) => ({
	...(await importOriginal<typeof import('svelte')>()),
	onDestroy: vi.fn()
}));

import { attributeWrites } from '#lib/client/configuration-api.ts';
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { UnsavedChanges } from '#lib/shared/app/unsaved-changes.svelte.ts';
import { scriptFetch } from '#lib/testing/http.ts';
import { attributeTypeChoices, createAttribute } from './attribute-draft.ts';
import { ConfigurationDraftState } from './configuration-draft-state.svelte.ts';

function openDraft(refresh: () => Promise<void> = async () => {}) {
	return new ConfigurationDraftState({
		refresh,
		attributes: [],
		agitations: [{ id: 'ag-1', text: 'Parking fees' }],
		languages: [{ id: 'lang-1', name: 'Spanish' }],
		worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
		configurationDraft: { hasUnsavedChanges: false }
	});
}

afterEach(() => {
	vi.unstubAllGlobals();
});

describe('ConfigurationDraftState', () => {
	it('starts clean when opened on a saved Worksite', () => {
		const draft = openDraft();

		expect(draft.hasUnsavedDraft).toBe(false);
		expect(draft.dirtySections).toEqual([]);
	});

	it('is clean again when an edited name is typed back to the saved one', () => {
		const draft = openDraft();

		draft.worksiteName = 'Warehouse';
		expect(draft.hasUnsavedDraft).toBe(true);

		draft.worksiteName = 'Depot';
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('is clean again when an added Agitation is removed', () => {
		const draft = openDraft();

		draft.agitations.input = 'Short breaks';
		draft.agitations.add();
		expect(draft.hasUnsavedDraft).toBe(true);
		expect(draft.agitations.visible.map((a) => a.text)).toEqual(['Parking fees', 'Short breaks']);

		const added = draft.agitations.visible[1];
		draft.agitations.remove(added.id);
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('discardAll puts every edit back to the saved Worksite', () => {
		const draft = openDraft();
		draft.worksiteName = 'Warehouse';
		draft.draftCommitteeGoal = '25';

		draft.discardAll();

		expect(draft.worksiteName).toBe('Depot');
		expect(draft.draftCommitteeGoal).toBe('10');
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('takes Attributes added and removed elsewhere, and keeps what is unsaved', () => {
		const field = (id: string, name: string): WorkerAttributeDefinition => ({
			id,
			name,
			kind: 'text',
			answers: []
		});
		const draft = openDraft();
		const [a, b, c, late] = ['a', 'b', 'c', 'late'].map((id) => field(id, id.toUpperCase()));
		draft.takeStoredAttributes([a, b, c]);
		expect(draft.hasUnsavedDraft).toBe(false);

		// Renamed A, deleted B, added New; elsewhere A and C went and Late arrived.
		draft.draftAttributes[0].name = 'Renamed';
		draft.deleteAttribute('b');
		draft.draftAttributes = [...draft.draftAttributes, createAttribute('new', 'New', 'text')];
		draft.takeStoredAttributes([b, late]);

		expect(draft.draftAttributes.map(({ name }) => name)).toEqual(['Renamed', 'New', 'LATE']);
		expect(draft.savedConfiguration.map(({ id }) => id)).toEqual(['b', 'late']);

		// A field this page is still saving is not added twice, and a half-typed value is kept.
		draft.draftAttributes[2].newOption = 'Half typed';
		draft.takeStoredAttributes([b, field('new', 'New')]);
		expect(draft.draftAttributes.map(({ name }) => name)).toEqual(['Renamed', 'New', 'LATE']);
	});

	it('offers Text only until the first Save, and only while there are no values', () => {
		const attribute = createAttribute('team', 'Team', 'category');
		expect(attributeTypeChoices(attribute, false)).toEqual(['category', 'tag', 'text']);
		expect(attributeTypeChoices(attribute, true)).toEqual(['category', 'tag']);
		expect(attributeTypeChoices({ ...attribute, newOption: 'Red' }, false)).not.toContain('text');
		const answers = [{ id: 'red', value: 'Red' }];
		expect(attributeTypeChoices({ ...attribute, answers }, false)).not.toContain('text');
		expect(attributeTypeChoices({ ...attribute, type: 'text' }, true)).toEqual(['text']);
	});

	it('keeps the draft and shows the error when a save fails', async () => {
		const { calls } = scriptFetch({
			'CALL changeWorksite': () => {
				throw new Error('disk full');
			}
		});
		const draft = openDraft();
		draft.worksiteName = 'Warehouse';

		await draft.saveAll();

		expect(draft.errorMessage).not.toBe('');
		expect(draft.worksiteName).toBe('Warehouse');
		expect(draft.hasUnsavedDraft).toBe(true);
		expect(draft.saving).toBe(false);
		// A failed save must not claim success; the error is announced by the bar instead.
		expect(draft.saveAnnouncement).toBe('');
		// The real client encoded the name the Rust core would have received.
		expect(calls).toEqual([
			{ method: 'CALL', path: 'changeWorksite', body: { name: 'Warehouse' } }
		]);
	});

	it('retries a failed save with the same payload and clears the error on success', async () => {
		let attempts = 0;
		const { calls } = scriptFetch({
			'CALL changeWorksite': () => {
				attempts += 1;
				if (attempts === 1) throw new Error('disk full');
				return {};
			}
		});
		const draft = openDraft();
		draft.worksiteName = 'Warehouse';
		await draft.saveAll();

		await draft.saveAll();

		expect(calls).toEqual([
			{ method: 'CALL', path: 'changeWorksite', body: { name: 'Warehouse' } },
			{ method: 'CALL', path: 'changeWorksite', body: { name: 'Warehouse' } }
		]);
		expect(draft.errorMessage).toBe('');
		expect(draft.savedWorksiteName).toBe('Warehouse');
		expect(draft.hasUnsavedDraft).toBe(false);
		// The bar unmounts once the draft is clean, so the completion is recorded for the
		// persistent live region.
		expect(draft.saveAnnouncement).toBe(String(m.configuration_save_bar_saved()));
	});

	it('retries a failed Agitation save with the same Agitations, new one included', async () => {
		let attempts = 0;
		const { calls } = scriptFetch({
			'CALL saveAgitations': () => {
				attempts += 1;
				if (attempts === 1) throw new Error('offline');
				return {};
			}
		});
		const draft = openDraft();
		draft.agitations.input = 'Short breaks';
		draft.agitations.add();
		await draft.saveAll();

		await draft.saveAll();

		const [first, second] = calls;
		expect(second).toEqual(first);
		expect(first.body).toEqual({
			agitations: [
				{ id: 'ag-1', text: 'Parking fees' },
				{ id: expect.any(String), text: 'Short breaks' }
			],
			known: [{ id: 'ag-1', text: 'Parking fees' }]
		});
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('asks before leaving a dirty draft, and cancelling keeps the draft', async () => {
		const draft = openDraft();
		const guard = new UnsavedChanges(() => draft.hasUnsavedDraft);
		draft.worksiteName = 'Warehouse';
		let switched = 0;

		await guard.request({
			title: 'Discard unsaved changes?',
			description: 'Switching Worksite.',
			confirmLabel: 'Switch',
			run: () => {
				switched += 1;
			}
		});
		expect(guard.open).toBe(true);
		expect(switched).toBe(0);

		guard.stay();

		expect(guard.open).toBe(false);
		expect(switched).toBe(0);
		expect(draft.worksiteName).toBe('Warehouse');
		expect(draft.hasUnsavedDraft).toBe(true);
	});

	it('switches Worksite without asking when the draft is clean', async () => {
		const draft = openDraft();
		const guard = new UnsavedChanges(() => draft.hasUnsavedDraft);
		let switched = 0;

		await guard.request({
			title: 't',
			description: 'd',
			confirmLabel: 'c',
			run: () => {
				switched += 1;
			}
		});

		expect(switched).toBe(1);
		expect(guard.open).toBe(false);
	});
});

describe('ConfigurationDraftState Attribute moves', () => {
	function openDraftWithAttributes(attributes: WorkerAttributeDefinition[]) {
		return new ConfigurationDraftState({
			refresh: async () => {},
			attributes,
			agitations: [],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});
	}

	const savedAttributes: WorkerAttributeDefinition[] = [
		{
			id: 'region',
			name: 'Region',
			kind: 'category',
			answers: [
				{ id: 'central', value: 'Central' },
				{ id: 'store', value: 'Store A', parentId: 'central' },
				{ id: 'floor', value: 'Floor', parentId: 'store' },
				{ id: 'aisle', value: 'Aisle', parentId: 'floor' },
				{ id: 'shelf', value: 'Shelf', parentId: 'aisle' },
				{ id: 'north', value: 'North' }
			]
		},
		{
			id: 'site',
			name: 'Site',
			kind: 'tag',
			answers: [
				{ id: 'depot', value: 'Depot' },
				{ id: 'dock', value: 'Dock', parentId: 'depot' },
				{ id: 'bay', value: 'Bay 1', parentId: 'dock' }
			]
		}
	];

	function attributeIds(draft: ConfigurationDraftState) {
		return draft.draftAttributes.map((attribute) => attribute.id);
	}

	it('moves a deep branch into another Attribute, expands the target, and marks the draft dirty', () => {
		const draft = openDraftWithAttributes(savedAttributes);

		const moved = draft.answers.moveAnswerToAttribute(
			{ attributeId: 'region', answerId: 'store' },
			{ attributeId: 'site', parentId: 'bay' }
		);

		expect(moved).toBe(true);
		expect(attributeIds(draft)).toEqual(['region', 'site']);
		expect(draft.draftAttributes[1].answers.map((answer) => answer.id)).toEqual([
			'depot',
			'dock',
			'bay',
			'store',
			'floor',
			'aisle',
			'shelf'
		]);
		expect(draft.expandedIds.has('site')).toBe(true);
		expect(draft.expandedIds.has('bay')).toBe(true);
		expect(draft.dirtyAttributes).toBe(true);
		expect(draft.hasUnsavedDraft).toBe(true);
	});

	it('refuses a move the core cannot take, names the reason on the source, and keeps the draft', () => {
		const draft = openDraftWithAttributes(savedAttributes);

		const moved = draft.answers.moveAnswerToAttribute(
			{ attributeId: 'region', answerId: 'store' },
			{ attributeId: 'site', parentId: 'nope' }
		);

		expect(moved).toBe(false);
		expect(draft.draftAttributes[0].moveError).toBe(m.configuration_move_refused_target_missing());
		expect(draft.draftAttributes[0].answers).toHaveLength(6);
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('does not move anything while a save is running', () => {
		const draft = openDraftWithAttributes(savedAttributes);
		draft.saving = true;

		const moved = draft.answers.moveAnswerToAttribute(
			{ attributeId: 'region', answerId: 'store' },
			{ attributeId: 'site', parentId: 'bay' }
		);

		expect(moved).toBe(false);
		expect(attributeIds(draft)).toEqual(['region', 'site']);
		expect(draft.draftAttributes[0].answers).toHaveLength(6);
	});

	it('promotes a branch to a new Attribute after its source and expands it', () => {
		const draft = openDraftWithAttributes(savedAttributes);

		const promoted = draft.answers.promoteAnswerToAttribute({
			attributeId: 'region',
			answerId: 'store'
		});

		expect(promoted).toBe(true);
		expect(attributeIds(draft)).toEqual(['region', 'store', 'site']);
		expect(draft.expandedIds.has('store')).toBe(true);
		expect(draft.hasUnsavedDraft).toBe(true);
	});

	it('refuses a promotion whose label names an existing Attribute', () => {
		const draft = openDraftWithAttributes([
			{
				...savedAttributes[0],
				answers: [
					...savedAttributes[0].answers,
					{ id: 'site-label', value: 'site', parentId: 'north' }
				]
			},
			savedAttributes[1]
		]);

		const promoted = draft.answers.promoteAnswerToAttribute({
			attributeId: 'region',
			answerId: 'site-label'
		});

		expect(promoted).toBe(false);
		expect(attributeIds(draft)).toEqual(['region', 'site']);
		expect(draft.draftAttributes[0].moveError).toBe(m.configuration_attribute_name_exists());
	});

	it('discardAll restores the saved configuration after a move and a promotion', () => {
		const draft = openDraftWithAttributes(savedAttributes);
		draft.answers.moveAnswerToAttribute(
			{ attributeId: 'region', answerId: 'store' },
			{ attributeId: 'site', parentId: 'bay' }
		);
		draft.answers.promoteAnswerToAttribute({ attributeId: 'region', answerId: 'north' });

		draft.discardAll();

		expect(attributeIds(draft)).toEqual(['region', 'site']);
		expect(draft.draftAttributes[0].answers.map((answer) => answer.id)).toEqual([
			'central',
			'store',
			'floor',
			'aisle',
			'shelf',
			'north'
		]);
		expect(draft.draftAttributes[1].answers.map((answer) => answer.id)).toEqual([
			'depot',
			'dock',
			'bay'
		]);
		expect(draft.expandedIds.size).toBe(0);
		expect(draft.hasUnsavedDraft).toBe(false);
	});
});

describe('ConfigurationDraftState five-level Attribute answers', () => {
	// Region: Central > Store A > Floor > Aisle > Shelf, and North > North 2 > North 3 > North 4 > North 5.
	const deepRegion: WorkerAttributeDefinition = {
		id: 'region',
		name: 'Region',
		kind: 'category',
		answers: [
			{ id: 'central', value: 'Central' },
			{ id: 'store', value: 'Store A', parentId: 'central' },
			{ id: 'floor', value: 'Floor', parentId: 'store' },
			{ id: 'aisle', value: 'Aisle', parentId: 'floor' },
			{ id: 'shelf', value: 'Shelf', parentId: 'aisle' },
			{ id: 'north', value: 'North' },
			{ id: 'north-2', value: 'North 2', parentId: 'north' },
			{ id: 'north-3', value: 'North 3', parentId: 'north-2' },
			{ id: 'north-4', value: 'North 4', parentId: 'north-3' },
			{ id: 'north-5', value: 'North 5', parentId: 'north-4' }
		]
	};

	function openDeep() {
		return new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [deepRegion],
			agitations: [],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});
	}

	function parentOf(draft: ConfigurationDraftState, answerId: string) {
		return draft.draftAttributes[0].answers.find((answer) => answer.id === answerId)?.parentId;
	}

	it('adds an answer at level 4 under level 3, and at level 5 under level 4', () => {
		const draft = openDeep();
		const region = draft.draftAttributes[0];

		region.newOption = 'Bay';
		expect(draft.answers.addAttributeOption(region, 'floor')).not.toBeNull();
		region.newOption = 'Bin';
		expect(draft.answers.addAttributeOption(region, 'aisle')).not.toBeNull();

		expect(region.answers.find((answer) => answer.value === 'Bay')?.parentId).toBe('floor');
		expect(region.answers.find((answer) => answer.value === 'Bin')?.parentId).toBe('aisle');
		expect(region.newOptionError).toBe('');
	});

	it('adds a row composer value without disturbing the foot composer text', () => {
		const draft = openDeep();
		const region = draft.draftAttributes[0];
		region.newOption = 'Bay';

		expect(draft.answers.addAttributeOption(region, 'floor', 'Aisle 2')).not.toBeNull();
		expect(region.newOption).toBe('Bay');
		expect(region.answers.find((answer) => answer.value === 'Aisle 2')?.parentId).toBe('floor');
		expect(region.answers.some((answer) => answer.value === 'Bay')).toBe(false);
		expect(region.newOptionError).toBe('');
	});

	it('refuses a level-5 answer whose label repeats a sibling under the same level-4 parent', () => {
		const draft = openDeep();
		const region = draft.draftAttributes[0];
		region.newOption = 'Bin';
		draft.answers.addAttributeOption(region, 'aisle');

		region.newOption = 'bin';
		expect(draft.answers.addAttributeOption(region, 'aisle')).toBeNull();
		expect(region.newOptionError).toBe(m.configuration_option_exists());
		expect(region.answers.filter((answer) => answer.parentId === 'aisle')).toHaveLength(2);
	});

	it('renames a level-5 answer, and refuses a rename that repeats a level-5 sibling', () => {
		const draft = openDeep();
		const region = draft.draftAttributes[0];
		region.newOption = 'Bin';
		draft.answers.addAttributeOption(region, 'aisle');
		const binId = region.answers.find((answer) => answer.value === 'Bin')?.id;

		expect(draft.answers.renameAttributeAnswer('region', 'shelf', 'Shelf B')).toEqual({
			status: 'ok'
		});
		expect(region.answers.find((answer) => answer.id === 'shelf')?.value).toBe('Shelf B');

		expect(draft.answers.renameAttributeAnswer('region', 'shelf', 'bin')).toEqual({
			status: 'duplicate',
			survivorId: binId
		});
		expect(region.answers.find((answer) => answer.id === 'shelf')?.value).toBe('Shelf B');
	});

	it('renames a level-4 answer in place', () => {
		const draft = openDeep();

		expect(draft.answers.renameAttributeAnswer('region', 'aisle', 'Aisle 2')).toEqual({
			status: 'ok'
		});
		expect(draft.draftAttributes[0].answers.find((answer) => answer.id === 'aisle')?.value).toBe(
			'Aisle 2'
		);
	});

	it('moves a level-5 answer up to level 2 and accepts it', () => {
		const draft = openDeep();

		draft.answers.moveAttributeAnswer('region', 'shelf', 'store');

		expect(parentOf(draft, 'shelf')).toBe('store');
		expect(draft.draftAttributes[0].moveError).toBe('');
		expect(draft.hasUnsavedDraft).toBe(true);
	});

	it('moves a level-2 branch under a level-5-deep answer outside it and accepts it', () => {
		const draft = openDeep();

		draft.answers.moveAttributeAnswer('region', 'store', 'north-5');

		expect(parentOf(draft, 'store')).toBe('north-5');
		expect(parentOf(draft, 'floor')).toBe('store');
		expect(parentOf(draft, 'shelf')).toBe('aisle');
		expect(draft.draftAttributes[0].moveError).toBe('');
	});

	it('refuses to move an answer under its own level-5 descendant and keeps its parent', () => {
		const draft = openDeep();

		draft.answers.moveAttributeAnswer('region', 'store', 'shelf');

		expect(draft.draftAttributes[0].moveError).toBe(m.configuration_move_below_descendant());
		expect(parentOf(draft, 'store')).toBe('central');
	});
});

describe('ConfigurationDraftState Abbreviations (ADR 0046)', () => {
	function openWith(answers: WorkerAttributeDefinition['answers']) {
		return new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [{ id: 'dept', name: 'Department', kind: 'category', answers }],
			agitations: [],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});
	}

	const stored = [
		{
			id: 'a',
			value: 'Customer Service',
			abbreviation: 'Cust. Svc.',
			abbreviationOrigin: 'generated'
		},
		{ id: 'b', value: 'Maintenance', abbreviation: 'MX', abbreviationOrigin: 'edited' }
	] as const;

	it('editing a form makes the draft dirty and clearing it makes it clean again', () => {
		const draft = openWith([...stored]);

		draft.answers.editAbbreviation('dept', 'a', 'CS');
		expect(draft.dirtyAttributes).toBe(true);
		expect(draft.draftAttributes[0].answers[0]).toMatchObject({
			abbreviation: 'CS',
			abbreviationOrigin: 'edited'
		});

		draft.answers.editAbbreviation('dept', 'a', '');
		expect(draft.dirtyAttributes).toBe(false);
		expect(draft.draftAttributes[0].answers[0].abbreviationOrigin).toBeUndefined();
	});

	it('clearing an edited form drops the stale suggestion until the core answers again', () => {
		const draft = openWith([...stored]);
		draft.answers.suggestedAbbreviations.set('b', 'Maint.');

		draft.answers.editAbbreviation('dept', 'b', '');

		expect(draft.answers.abbreviationShown(draft.draftAttributes[0].answers[1])).toBe('');
	});

	it('a rename drops a generated form and keeps an edited one', () => {
		const draft = openWith([...stored]);

		draft.answers.renameAttributeAnswer('dept', 'a', 'Night Service');
		draft.answers.renameAttributeAnswer('dept', 'b', 'Facilities');

		const [a, b] = draft.draftAttributes[0].answers;
		expect(a).toEqual({ id: 'a', value: 'Night Service' });
		expect(b).toMatchObject({
			value: 'Facilities',
			abbreviation: 'MX',
			abbreviationOrigin: 'edited'
		});
	});

	it('shows the core suggestion for a generated value and the typed text for an edited one', () => {
		const draft = openWith([...stored]);
		draft.answers.suggestedAbbreviations.set('a', 'Night Svc.');

		expect(draft.answers.abbreviationShown(draft.draftAttributes[0].answers[0])).toBe('Night Svc.');
		expect(draft.answers.abbreviationShown(draft.draftAttributes[0].answers[1])).toBe('MX');
	});

	it('blocks Save while an edited form is beyond the limit and allows it once it fits', () => {
		const draft = openWith([...stored]);

		draft.answers.editAbbreviation('dept', 'a', 'Eleven char');
		expect(draft.canSave).toBe(false);

		draft.answers.editAbbreviation('dept', 'a', 'Ten chars!!');
		expect(draft.canSave).toBe(false);
		draft.answers.editAbbreviation('dept', 'a', 'Ten chars!');
		expect(draft.canSave).toBe(true);
	});

	it('saves an edited form with its origin and leaves a generated one to the core', async () => {
		const { calls } = scriptFetch({ 'CALL saveAttributes': () => ({ body: [] }) });
		const draft = openWith([...stored]);
		draft.answers.editAbbreviation('dept', 'a', 'CS');

		await draft.saveAll();

		expect(calls).toEqual([
			{
				method: 'CALL',
				path: 'saveAttributes',
				body: {
					attributes: [
						{
							id: 'dept',
							name: 'Department',
							kind: 'category',
							options: [
								{
									id: 'a',
									value: 'Customer Service',
									abbreviation: 'CS',
									abbreviationOrigin: 'edited'
								},
								{ id: 'b', value: 'Maintenance', abbreviation: 'MX', abbreviationOrigin: 'edited' }
							]
						}
					],
					known: [{ id: 'dept', name: 'Department', kind: 'category', options: [...stored] }]
				}
			}
		]);
		// The saved configuration holds the edited forms, so the draft is clean afterwards.
		expect(draft.dirtyAttributes).toBe(false);
	});

	it('asks the core for suggestions without touching the save path', async () => {
		const { calls } = scriptFetch({
			'CALL suggestAbbreviations': () => ({
				body: [
					{
						attributeId: 'dept',
						answerId: 'a',
						abbreviation: 'Night Svc.',
						abbreviationOrigin: 'generated'
					},
					{ attributeId: 'dept', answerId: 'b', abbreviation: 'MX', abbreviationOrigin: 'edited' }
				]
			})
		});
		const draft = openWith([...stored]);
		draft.answers.renameAttributeAnswer('dept', 'a', 'Night Service');

		await draft.answers.loadSuggestions();

		expect(calls).toHaveLength(1);
		expect(calls[0].path).toBe('suggestAbbreviations');
		expect(draft.answers.abbreviationShown(draft.draftAttributes[0].answers[0])).toBe('Night Svc.');
		expect([...draft.answers.suggestedAbbreviations.keys()]).toEqual(['a']);
	});
});

describe('ConfigurationDraftState refresh after a save', () => {
	it('asks for one refresh after a save of several parts', async () => {
		scriptFetch({
			'CALL changeWorksite': () => ({}),
			'CALL saveAgitations': () => ({})
		});
		const refresh = vi.fn(async () => {});
		const draft = openDraft(refresh);
		draft.worksiteName = 'Warehouse';
		draft.agitations.input = 'Short breaks';
		draft.agitations.add();

		await draft.saveAll();

		expect(refresh).toHaveBeenCalledTimes(1);
		expect(draft.refreshErrorMessage).toBe('');
	});

	it('also refreshes when only part of a save succeeds', async () => {
		scriptFetch({
			'CALL changeWorksite': () => ({}),
			'CALL saveAgitations': () => {
				throw new Error('disk full');
			}
		});
		const refresh = vi.fn(async () => {});
		const draft = openDraft(refresh);
		draft.worksiteName = 'Warehouse';
		draft.agitations.input = 'Short breaks';
		draft.agitations.add();

		await draft.saveAll();

		expect(refresh).toHaveBeenCalledTimes(1);
		expect(draft.errorMessage).not.toBe('');
	});

	it('says when the refresh fails, and a retry clears the message', async () => {
		scriptFetch({ 'CALL changeWorksite': () => ({}) });
		const refresh = vi.fn(async () => {}).mockRejectedValueOnce(new Error('offline'));
		const draft = openDraft(refresh);
		draft.worksiteName = 'Warehouse';

		await draft.saveAll();

		expect(draft.refreshErrorMessage).toBe(String(m.configuration_refresh_failed()));
		expect(draft.saving).toBe(false);

		await draft.retryRefresh();

		expect(refresh).toHaveBeenCalledTimes(2);
		expect(draft.refreshErrorMessage).toBe('');
	});
});

describe('ConfigurationDraftState changes arriving from another device', () => {
	it('knows what it saved itself, so a failed refresh does not make the next Save outdated', async () => {
		const role = { id: 'role', name: 'Role', kind: 'text', options: [] };
		const pay = { id: 'pay', text: 'Pay' };
		const polish = { id: 'pl', name: 'Polish' };
		const { calls } = scriptFetch({
			'CALL saveAttributes': () => ({ body: [role] }),
			'CALL saveAgitations': () => ({ body: [pay] }),
			'CALL saveLanguages': () => ({ body: [polish] })
		});
		const draft = openDraft(async () => {
			throw new Error('offline');
		});
		const edit = (text: string) => {
			draft.draftAttributes = [...draft.draftAttributes, createAttribute(text, text, 'text')];
			draft.agitations.input = text;
			draft.agitations.add();
			draft.languages.input = text;
			draft.languages.add();
		};
		edit('One');
		await draft.saveAll();
		edit('Two');
		await draft.saveAll();

		expect(calls.slice(3).map((call) => (call.body as { known: unknown }).known)).toEqual([
			[role],
			[pay],
			[polish]
		]);
	});

	it.each([
		['saveAgitations', 'agitation_list_invalid', m.configuration_error_same_agitation()],
		['saveLanguages', 'language_list_invalid', m.configuration_error_same_language()]
	])('says what to do when %s refuses two of the same name', async (action, code, message) => {
		scriptFetch({ [`CALL ${action}`]: () => ({ status: 400, body: { code, message: 'No.' } }) });
		const draft = openDraft();
		const list = action === 'saveAgitations' ? draft.agitations : draft.languages;
		list.input = 'Twice';
		list.add();

		await draft.saveAll();

		expect(draft.errorMessage).toBe(message);
	});

	it('takes an Attribute rename, Type change, new value and reorder, and keeps them on an unrelated Save', async () => {
		const { calls } = scriptFetch({ 'CALL saveAttributes': () => ({ body: [] }) });
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [
				{
					id: 'dept',
					name: 'Department',
					kind: 'category',
					answers: [{ id: 'front', value: 'Front' }]
				},
				{
					id: 'shifts',
					name: 'Shifts',
					kind: 'tag',
					answers: [{ id: 'day', value: 'Day' }]
				}
			],
			agitations: [],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Another device renames Department, changes its Type, adds a value and puts Shifts first.
		const arrived: WorkerAttributeDefinition[] = [
			{
				id: 'shifts',
				name: 'Shifts',
				kind: 'tag',
				answers: [{ id: 'day', value: 'Day' }]
			},
			{
				id: 'dept',
				name: 'Division',
				kind: 'tag',
				answers: [
					{ id: 'front', value: 'Front' },
					{ id: 'night', value: 'Night' }
				]
			}
		];
		draft.takeStoredAttributes(arrived);

		expect(draft.draftAttributes.map((a) => [a.id, a.name, a.type])).toEqual([
			['shifts', 'Shifts', 'tag'],
			['dept', 'Division', 'tag']
		]);
		expect(draft.draftAttributes[1].answers.map((a) => a.value)).toEqual(['Front', 'Night']);
		expect(draft.hasUnsavedDraft).toBe(false);

		// An unrelated edit on this device saves without undoing what arrived from the other device.
		draft.answers.addAttributeOption(draft.draftAttributes[0], undefined, 'Swing');
		await draft.saveAll();

		expect(calls).toHaveLength(1);
		expect(calls[0].body).toMatchObject({
			attributes: [
				{
					id: 'shifts',
					name: 'Shifts',
					kind: 'tag',
					options: [{ id: 'day', value: 'Day' }, { value: 'Swing' }]
				},
				{
					id: 'dept',
					name: 'Division',
					kind: 'tag',
					options: [
						{ id: 'front', value: 'Front' },
						{ id: 'night', value: 'Night' }
					]
				}
			],
			known: attributeWrites(arrived)
		});
	});

	it('keeps unsaved local Attribute edits when another device edits the same Attribute', async () => {
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [
				{
					id: 'dept',
					name: 'Department',
					kind: 'category',
					answers: [{ id: 'front', value: 'Front' }]
				},
				{
					id: 'shifts',
					name: 'Shifts',
					kind: 'tag',
					answers: [{ id: 'day', value: 'Day' }]
				}
			],
			agitations: [],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Local user renames Department, adds an answer, and reorders Shifts first.
		draft.draftAttributes[0].name = 'Team';
		draft.answers.addAttributeOption(draft.draftAttributes[0], undefined, 'Evening');
		draft.moveAttribute('shifts', -1);

		// Another device renames Department to Division, renames Front to Lobby, and adds Back > Loading.
		draft.takeStoredAttributes([
			{
				id: 'dept',
				name: 'Division',
				kind: 'category',
				answers: [
					{ id: 'front', value: 'Lobby' },
					{ id: 'back', value: 'Back' },
					{ id: 'loading', value: 'Loading', parentId: 'back' }
				]
			},
			{
				id: 'shifts',
				name: 'Rota',
				kind: 'tag',
				answers: [{ id: 'day', value: 'Day' }]
			}
		]);

		// Local order, local rename and local new value are kept; untouched fields and remote branch arrive.
		expect(draft.draftAttributes.map((a) => [a.id, a.name])).toEqual([
			['shifts', 'Rota'],
			['dept', 'Team']
		]);
		expect(draft.draftAttributes[1].answers.map((a) => [a.value, a.parentId ?? null])).toEqual([
			['Lobby', null],
			['Evening', null],
			['Back', null],
			['Loading', 'back']
		]);
		expect(draft.dirtyAttributes).toBe(true);
	});

	it('takes Agitation renames, additions and removals from another device, and keeps them on Save', async () => {
		const { calls } = scriptFetch({ 'CALL saveAgitations': () => ({}) });
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [],
			agitations: [
				{ id: 'ag-1', text: 'Parking fees' },
				{ id: 'ag-2', text: 'Short breaks' }
			],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Another device renames Parking fees, removes Short breaks, and adds Cold rooms.
		draft.takeStoredAgitations([
			{ id: 'ag-1', text: 'Parking costs' },
			{ id: 'ag-3', text: 'Cold rooms' }
		]);

		expect(draft.agitations.visible.map((a) => [a.id, a.text])).toEqual([
			['ag-3', 'Cold rooms'],
			['ag-1', 'Parking costs']
		]);
		expect(draft.hasUnsavedDraft).toBe(false);

		// Local user adds an unrelated Agitation; Save keeps what arrived from the other device.
		draft.agitations.input = 'Late schedules';
		draft.agitations.add();
		await draft.saveAll();

		expect(calls).toHaveLength(1);
		expect(calls[0].body).toEqual({
			agitations: [
				{ id: 'ag-1', text: 'Parking costs' },
				{ id: 'ag-3', text: 'Cold rooms' },
				{ id: expect.any(String), text: 'Late schedules' }
			],
			known: [
				{ id: 'ag-1', text: 'Parking costs' },
				{ id: 'ag-3', text: 'Cold rooms' }
			]
		});
	});

	it('keeps unsaved local Agitation edits when another device changes Agitations', () => {
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [],
			agitations: [
				{ id: 'ag-1', text: 'Parking fees' },
				{ id: 'ag-2', text: 'Short breaks' }
			],
			languages: [],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Local user renames ag-1; another device also renames ag-1 and ag-2, and adds ag-3.
		draft.agitations.rename('ag-1', 'Parking passes');
		draft.takeStoredAgitations([
			{ id: 'ag-1', text: 'Parking costs' },
			{ id: 'ag-2', text: 'Break length' },
			{ id: 'ag-3', text: 'Cold rooms' }
		]);

		expect(draft.agitations.visible.map((a) => [a.id, a.text])).toEqual([
			['ag-2', 'Break length'],
			['ag-3', 'Cold rooms'],
			['ag-1', 'Parking passes']
		]);
		expect(draft.dirtyAgitations).toBe(true);
	});

	it('takes Language renames, additions and removals from another device, and keeps them on Save', async () => {
		const { calls } = scriptFetch({ 'CALL saveLanguages': () => ({}) });
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [],
			agitations: [],
			languages: [
				{ id: 'lang-1', name: 'Spanish' },
				{ id: 'lang-2', name: 'French' }
			],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Another device renames Spanish, removes French, and adds Vietnamese.
		draft.takeStoredLanguages([
			{ id: 'lang-1', name: 'Español' },
			{ id: 'lang-3', name: 'Vietnamese' }
		]);

		expect(draft.languages.visible.map((l) => [l.id, l.name])).toEqual([
			['lang-1', 'Español'],
			['lang-3', 'Vietnamese']
		]);
		expect(draft.hasUnsavedDraft).toBe(false);

		// Local user adds an unrelated Language; Save keeps what arrived from the other device.
		draft.languages.input = 'Tagalog';
		draft.languages.add();
		await draft.saveAll();

		expect(calls).toHaveLength(1);
		expect(calls[0].body).toEqual({
			languages: [
				{ id: 'lang-1', name: 'Español' },
				{ id: 'lang-3', name: 'Vietnamese' },
				{ id: expect.any(String), name: 'Tagalog' }
			],
			known: [
				{ id: 'lang-1', name: 'Español' },
				{ id: 'lang-3', name: 'Vietnamese' }
			]
		});
	});

	it('keeps unsaved local Language edits when another device changes Languages', () => {
		const draft = new ConfigurationDraftState({
			refresh: async () => {},
			attributes: [],
			agitations: [],
			languages: [
				{ id: 'lang-1', name: 'Spanish' },
				{ id: 'lang-2', name: 'French' }
			],
			worksite: { id: 'ws-1', name: 'Depot', committeeGoal: 10 },
			configurationDraft: { hasUnsavedChanges: false }
		});

		// Local user renames lang-1; another device renames lang-1 and lang-2, and adds lang-3.
		draft.languages.rename('lang-1', 'Castilian');
		draft.takeStoredLanguages([
			{ id: 'lang-1', name: 'Español' },
			{ id: 'lang-2', name: 'Français' },
			{ id: 'lang-3', name: 'Vietnamese' }
		]);

		expect(draft.languages.visible.map((l) => [l.id, l.name])).toEqual([
			['lang-1', 'Castilian'],
			['lang-2', 'Français'],
			['lang-3', 'Vietnamese']
		]);
		expect(draft.dirtyLanguages).toBe(true);
	});
});
