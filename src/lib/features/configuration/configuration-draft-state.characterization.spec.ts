/**
 * Pins the Configuration draft's editing and save-protocol surface as it behaves today, ahead
 * of splitting `configuration-draft-state.svelte.ts` by concern: the Attribute list, answer
 * ordering, shared Agitation and Language lists, the saving lock, and the preview-then-save
 * flow. Specced through the class with a scripted `fetch`; synthetic names only.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('svelte', async (importOriginal) => ({
	...(await importOriginal<typeof import('svelte')>()),
	onDestroy: vi.fn()
}));

import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { scriptFetch } from '#lib/testing/http.ts';
import { ConfigurationDraftState } from './configuration-draft-state.svelte.ts';

afterEach(() => vi.unstubAllGlobals());

const attributes: WorkerAttributeDefinition[] = [
	{
		id: 'dept',
		name: 'Department',
		kind: 'category',
		answers: [
			{ id: 'front', value: 'Front' },
			{ id: 'back', value: 'Back' },
			{ id: 'tills', value: 'Tills', parentId: 'front' }
		]
	},
	{ id: 'shifts', name: 'Shifts', kind: 'tag', answers: [{ id: 'day', value: 'Day' }] }
];

function open(initial: WorkerAttributeDefinition[] = attributes) {
	return new ConfigurationDraftState({
		refresh: async () => {},
		attributes: initial,
		agitations: [
			{ id: 'pay', text: 'Pay' },
			{ id: 'hours', text: 'Hours' }
		],
		languages: [
			{ id: 'greek', name: 'Greek' },
			{ id: 'latin', name: 'Latin' }
		],
		worksite: { id: 'ws-1', name: 'Harbour Depot', committeeGoal: 10 },
		configurationDraft: { hasUnsavedChanges: false }
	});
}

const submit = () => ({ preventDefault: vi.fn() }) as unknown as SubmitEvent;

describe('Attribute list', () => {
	it('adds an Attribute through the form, expands it and closes the form', () => {
		vi.stubGlobal('document', { getElementById: () => null });
		const draft = open();
		draft.openAddForm();
		expect(draft.addFormOpen).toBe(true);
		draft.addAttributeName = '  Seniority ';
		draft.addAttributeType = 'tag';
		const event = submit();
		draft.submitAddAttribute(event);
		expect(event.preventDefault).toHaveBeenCalled();
		const added = draft.draftAttributes.at(-1)!;
		expect(added).toMatchObject({ name: 'Seniority', type: 'tag', answers: [] });
		expect(draft.expandedIds.has(added.id)).toBe(true);
		expect(draft.addFormOpen).toBe(false);
		expect(draft.dirtyAttributes).toBe(true);
	});

	it('keeps the form open and shows the name error after a blank or duplicate name', () => {
		const draft = open();
		draft.openAddForm();
		expect(draft.addAttributeNameError).toBe('');
		draft.submitAddAttribute(submit());
		expect(draft.addAttempted).toBe(true);
		expect(draft.addAttributeNameError).not.toBe('');
		expect(draft.draftAttributes).toHaveLength(2);
		draft.addAttributeName = 'department';
		draft.submitAddAttribute(submit());
		expect(draft.draftAttributes).toHaveLength(2);
		expect(draft.addFormOpen).toBe(true);
	});

	it('resets the add form each time it opens', () => {
		const draft = open();
		draft.addAttributeName = 'stale';
		draft.addAttributeType = 'tag';
		draft.addAttempted = true;
		draft.openAddForm();
		expect([draft.addAttributeName, draft.addAttributeType, draft.addAttempted]).toEqual([
			'',
			'category',
			false
		]);
	});

	it('toggles an Attribute open and closed', () => {
		const draft = open();
		draft.toggleExpanded('dept');
		expect(draft.expandedIds.has('dept')).toBe(true);
		draft.toggleExpanded('dept');
		expect(draft.expandedIds.has('dept')).toBe(false);
	});

	it('moves an Attribute one place and reports a move that changes nothing', () => {
		const draft = open();
		expect(draft.moveAttribute('dept', -1)).toBe(false);
		expect(draft.moveAttribute('dept', 1)).toBe(true);
		expect(draft.draftAttributes.map((a) => a.id)).toEqual(['shifts', 'dept']);
		expect(draft.moveAttribute('dept', 1)).toBe(false);
	});

	it('asks before deleting, then removes the Attribute and closes the dialog', () => {
		const draft = open();
		draft.expandedIds.add('dept');
		draft.requestDeleteAttribute('dept');
		expect(draft.deleteDialogOpen).toBe(true);
		expect(draft.pendingDeleteAttribute?.name).toBe('Department');
		draft.deleteAttribute('dept');
		expect(draft.draftAttributes.map((a) => a.id)).toEqual(['shifts']);
		expect(draft.expandedIds.has('dept')).toBe(false);
		expect(draft.deleteDialogOpen).toBe(false);
		expect(draft.pendingDeleteAttribute).toBeUndefined();
	});
});

describe('Attribute answers', () => {
	it('refuses to remove a parent answer unless its branch goes too', () => {
		const draft = open();
		draft.answers.removeAttributeOption('dept', 'front');
		expect(draft.draftAttributes[0]!.removalError).not.toBe('');
		expect(draft.draftAttributes[0]!.answers.map((a) => a.id)).toEqual(['front', 'back', 'tills']);
		draft.answers.removeAttributeOption('dept', 'front', true);
		expect(draft.draftAttributes[0]!.answers.map((a) => a.id)).toEqual(['back']);
		expect(draft.draftAttributes[0]!.removalError).toBe('');
	});

	it('removes a leaf answer, and ignores an unknown Attribute', () => {
		const draft = open();
		draft.answers.removeAttributeOption('dept', 'tills');
		expect(draft.answers.answerOrder('dept')).toEqual(['front', 'back']);
		draft.answers.removeAttributeOption('nope', 'x');
		expect(draft.answers.answerOrder('nope')).toEqual([]);
	});

	it('orders siblings: a step reports its new place, an end returns null', () => {
		const draft = open();
		expect(draft.answers.answerSiblingPlace('dept', 'front')).toEqual({ position: 1, count: 2 });
		expect(draft.answers.moveAnswerSibling('dept', 'front', -1)).toBeNull();
		expect(draft.answers.moveAnswerSibling('dept', 'front', 1)).toEqual({ position: 2, count: 2 });
		expect(draft.answers.answerOrder('dept').indexOf('back')).toBeLessThan(
			draft.answers.answerOrder('dept').indexOf('front')
		);
	});

	it('puts a value before or after a sibling, and refuses a non-sibling', () => {
		const draft = open();
		expect(draft.answers.moveAnswerBeside('dept', 'back', 'front', false)).toBe(true);
		expect(draft.answers.answerOrder('dept').slice(0, 2)).toEqual(['back', 'front']);
		expect(draft.answers.moveAnswerBeside('dept', 'back', 'tills', true)).toBe(false);
		expect(draft.answers.moveAnswerBeside('dept', 'back', 'back', true)).toBe(false);
	});

	it('restores a remembered answer order', () => {
		const draft = open();
		const before = draft.answers.answerOrder('dept');
		draft.answers.moveAnswerSibling('dept', 'front', 1);
		expect(draft.answers.answerOrder('dept')).not.toEqual(before);
		draft.answers.restoreAnswerOrder('dept', before);
		expect(draft.answers.answerOrder('dept')).toEqual(before);
	});

	it('folds an answer into a sibling and keeps the draft dirty until Discard', () => {
		const draft = open();
		draft.answers.mergeAttributeAnswer('dept', 'back', 'front');
		expect(draft.dirtyAttributes).toBe(true);
		draft.discardAll();
		expect(draft.dirtyAttributes).toBe(false);
		expect(draft.answers.answerOrder('dept')).toEqual(['front', 'back', 'tills']);
	});
});

describe('Agitations and Languages', () => {
	it('adds through the form and refuses a duplicate with an error', () => {
		const draft = open();
		draft.agitations.input = ' Breaks ';
		const event = submit();
		draft.agitations.submit(event);
		expect(event.preventDefault).toHaveBeenCalled();
		expect(draft.agitations.visible.map((a) => a.text)).toEqual(['Breaks', 'Hours', 'Pay']);
		expect(draft.agitations.input).toBe('');
		draft.agitations.input = 'pay';
		draft.agitations.add();
		expect(draft.agitations.error).not.toBe('');
		expect(draft.agitations.visible).toHaveLength(3);

		draft.languages.input = 'Coptic';
		draft.languages.submit(submit());
		expect(draft.languages.visible.map((l) => l.name)).toEqual(['Coptic', 'Greek', 'Latin']);
		draft.languages.input = 'greek';
		draft.languages.add();
		expect(draft.languages.error).not.toBe('');
	});

	it('renames only to a new, non-blank text and says why otherwise', () => {
		const draft = open();
		expect(draft.agitations.rename('pay', 'Wages')).toEqual({ status: 'ok' });
		expect(draft.agitations.visible.map((a) => a.text)).toEqual(['Hours', 'Wages']);
		expect(draft.agitations.rename('pay', ' ')).toEqual({ status: 'blank' });
		expect(draft.agitations.rename('pay', 'Hours')).toMatchObject({
			status: 'duplicate',
			survivorId: 'hours'
		});
		expect(draft.languages.rename('greek', 'Hellenic')).toEqual({ status: 'ok' });
		expect(draft.languages.rename('greek', 'Latin')).toMatchObject({ status: 'duplicate' });
		expect(draft.languages.visible[0]!.name).toBe('Hellenic');
	});

	it('removes, and folds an entry out of sight until Save', () => {
		const draft = open();
		draft.agitations.remove('hours');
		expect(draft.agitations.visible.map((a) => a.id)).toEqual(['pay']);
		draft.agitations.merge('pay', 'hours');
		draft.languages.remove('latin');
		expect(draft.languages.visible.map((l) => l.id)).toEqual(['greek']);
		draft.languages.merge('greek', 'latin');
		expect(draft.dirtyAgitations).toBe(true);
		expect(draft.dirtyLanguages).toBe(true);
		draft.discardAll();
		expect(draft.agitations.visible).toHaveLength(2);
		expect(draft.languages.visible).toHaveLength(2);
	});
});

describe('the saving lock', () => {
	it('ignores edits while a save is running', () => {
		const draft = open();
		draft.saving = true;
		draft.answers.removeAttributeOption('dept', 'tills');
		draft.answers.editAbbreviation('dept', 'front', 'F');
		expect(draft.answers.moveAnswerSibling('dept', 'front', 1)).toBeNull();
		expect(draft.answers.moveAnswerBeside('dept', 'back', 'front', false)).toBe(false);
		expect(draft.moveAttribute('dept', 1)).toBe(false);
		draft.requestDeleteAttribute('dept');
		draft.deleteAttribute('dept');
		draft.agitations.remove('pay');
		draft.agitations.merge('pay', 'hours');
		draft.languages.remove('greek');
		draft.languages.merge('greek', 'latin');
		draft.answers.mergeAttributeAnswer('dept', 'back', 'front');
		draft.discardAll();
		draft.saving = false;
		expect(draft.hasUnsavedDraft).toBe(false);
		expect(draft.deleteDialogOpen).toBe(false);
		expect(draft.draftAttributes).toHaveLength(2);
	});
});

describe('the preview-then-save flow', () => {
	const lossyPreview = {
		base: 'base-1',
		changes: [
			{
				entity: 'agitation',
				id: 'pay',
				operation: 'remove',
				affectedWorkers: 2,
				lossyWorkers: 2,
				discardedValues: 0
			}
		],
		totals: { affectedWorkers: 2, lossyWorkers: 2, discardedValues: 0, affectedDrafts: 0 },
		removedAnswers: [],
		removedAttributes: [],
		cardinality: [],
		moves: [],
		attributeMoves: [],
		modeChanges: [],
		abbreviations: []
	};

	it('saves a harmless edit straight away, with no preview request', async () => {
		const { calls } = scriptFetch({ 'CALL changeWorksite': () => ({ body: {} }) });
		const draft = open();
		draft.worksiteName = 'Dockside Depot';
		await draft.saveAll();
		expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual(['CALL changeWorksite']);
		expect(draft.hasUnsavedDraft).toBe(false);
		expect(draft.saveAnnouncement).not.toBe('');
		expect(draft.saving).toBe(false);
	});

	it('previews a removal, holds it for confirmation, and cancel keeps the draft', async () => {
		const { calls } = scriptFetch({
			'CALL previewConfiguration': () => ({ body: lossyPreview })
		});
		const draft = open();
		draft.agitations.remove('pay');
		await draft.saveAll();
		expect(calls.map((call) => call.path)).toEqual(['previewConfiguration']);
		expect(draft.previewFlow.open).toBe(true);
		expect(draft.previewFlow.requiresConfirmation).toBe(true);
		expect(draft.previewFlow.sharedLoss).toBe(true);
		expect(draft.previewFlow.totals).toEqual(lossyPreview.totals);
		expect(draft.previewFlow.loading).toBe(false);
		draft.previewFlow.cancel();
		expect(draft.previewFlow.open).toBe(false);
		expect(draft.previewFlow.preview).toBeNull();
		expect(draft.dirtyAgitations).toBe(true);
	});

	it('confirming a preview hands back to the same save', async () => {
		const { calls } = scriptFetch({
			'CALL previewConfiguration': () => ({ body: lossyPreview }),
			'CALL saveAgitations': () => ({})
		});
		const draft = open();
		draft.agitations.remove('pay');
		await draft.saveAll();
		draft.previewFlow.confirm();
		await vi.waitFor(() => expect(draft.saving).toBe(false));
		await vi.waitFor(() => expect(draft.dirtyAgitations).toBe(false));
		expect(calls.map((call) => `${call.method} ${call.path}`)).toEqual([
			'CALL previewConfiguration',
			'CALL saveAgitations'
		]);
	});

	it('confirming a removed Attribute saves it with the base and resolutions of the preview', async () => {
		const removal = {
			...lossyPreview,
			changes: [{ ...lossyPreview.changes[0], entity: 'attribute', id: 'shifts' }],
			removedAttributes: [
				{
					attributeId: 'shifts',
					answerIds: ['day'],
					affectedWorkers: 2,
					affectedDrafts: 0,
					removedValues: 2,
					holders: [
						{
							workerId: 'w1',
							workerName: 'Ada',
							kind: 'worker',
							value: ['day'],
							emptyIfUnanswered: true,
							replacements: []
						}
					]
				}
			]
		};
		const { calls } = scriptFetch({
			'CALL previewConfiguration': () => ({ body: removal }),
			'CALL saveConfiguration': () => ({ body: [] })
		});
		const draft = open();
		draft.requestDeleteAttribute('shifts');
		draft.deleteAttribute('shifts');
		await draft.saveAll();
		draft.previewFlow.confirm();
		await vi.waitFor(() => expect(draft.dirtyAttributes).toBe(false));
		expect(calls.map((call) => call.path)).toEqual(['previewConfiguration', 'saveConfiguration']);
		expect(calls[1].body).toMatchObject({
			attributes: [{ id: 'dept' }],
			base: 'base-1',
			resolutions: { removedAttributes: [{ attributeId: 'shifts' }] },
			known: [{ id: 'dept' }, { id: 'shifts' }]
		});
	});

	it('saves without asking when the preview finds nothing to confirm', async () => {
		const { calls } = scriptFetch({
			'CALL previewConfiguration': () => ({
				body: { ...lossyPreview, changes: [], totals: { ...lossyPreview.totals, lossyWorkers: 0 } }
			}),
			'CALL saveAgitations': () => ({})
		});
		const draft = open();
		draft.agitations.remove('pay');
		await draft.saveAll();
		expect(draft.previewFlow.open).toBe(false);
		expect(calls.map((call) => call.path)).toEqual(['previewConfiguration', 'saveAgitations']);
	});

	it('keeps the draft and shows the failure when the preview is refused', async () => {
		scriptFetch({
			'CALL previewConfiguration': () => ({
				status: 200,
				body: { code: 'unexpected', message: 'Core is busy.' }
			})
		});
		const draft = open();
		draft.agitations.remove('pay');
		await draft.saveAll();
		expect(draft.previewFlow.open).toBe(false);
		expect(draft.errorMessage).not.toBe('');
		expect(draft.showSaveBar).toBe(true);
		expect(draft.dirtyAgitations).toBe(true);
		expect(draft.previewFlow.loading).toBe(false);
	});

	it('discarding closes an open preview and clears every error', async () => {
		scriptFetch({ 'CALL previewConfiguration': () => ({ body: lossyPreview }) });
		const draft = open();
		draft.agitations.remove('pay');
		await draft.saveAll();
		draft.errorMessage = 'old';
		draft.discardAll();
		expect(draft.previewFlow.open).toBe(false);
		expect(draft.errorMessage).toBe('');
		expect(draft.hasUnsavedDraft).toBe(false);
	});

	it('keeps the save failure on screen and the draft intact', async () => {
		scriptFetch({
			'CALL changeWorksite': () => ({ status: 500, body: { message: 'Disk full.' } })
		});
		const draft = open();
		draft.worksiteName = 'Dockside Depot';
		await draft.saveAll();
		expect(draft.errorMessage).not.toBe('');
		expect(draft.saving).toBe(false);
		expect(draft.hasUnsavedDraft).toBe(true);
	});

	it('retries only the data refresh', async () => {
		const draft = open();
		await draft.retryRefresh();
		expect(draft.saving).toBe(false);
		expect(draft.refreshErrorMessage).toBe('');
	});
});
