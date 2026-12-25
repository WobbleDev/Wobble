import { afterEach, expect, it, vi } from 'vitest';
import { scriptFetch, type ScriptedReply } from '#lib/testing/http.ts';
import { deleteWorkerDraft, saveWorkerDraft, type WorkerDraftInput } from './worker-drafts-api.ts';

const update: WorkerDraftInput['update'] = {
	name: 'Ada L.',
	email: '',
	phone: '',
	assessment: 'Unassessed',
	attributes: {},
	languages: [],
	agitations: [],
	relationships: [],
	notes: []
};

afterEach(() => {
	vi.unstubAllGlobals();
});

it.each([null, { ...update, name: 'Ada Lovelace' }])(
	'sends the whole draft, with the record it was based on (%#)',
	async (base) => {
		const { calls } = scriptFetch({ 'CALL saveDraft': () => ({}) });
		const draft = { update, pendingNote: { text: 'half a note' }, base };

		// A draft read back carries its stamp, which the core does not take.
		const stored = { ...draft, updatedAt: '2026-01-02T03:04:05Z' };
		await saveWorkerDraft('w1', stored);

		expect(calls.map((call) => call.body)).toEqual([{ id: 'w1', ...draft }]);
	}
);

it('discards a draft in the Worksite it was discarded in, even after a switch', async () => {
	let active = 'first';
	vi.stubGlobal('localStorage', { getItem: () => active });
	let answerSave: (reply: ScriptedReply) => void = () => {};
	const { calls } = scriptFetch({
		'CALL saveDraft': () => new Promise<ScriptedReply>((resolve) => (answerSave = resolve)),
		'CALL deleteDraft': () => ({ body: 'w1' })
	});
	const saving = saveWorkerDraft('w1', { update, pendingNote: { text: '' }, base: null });
	const discarding = deleteWorkerDraft('w1');
	active = 'second';
	await vi.waitFor(() => expect(calls).toHaveLength(1));
	answerSave({});
	await Promise.all([saving, discarding]);

	const sent = JSON.parse(String(vi.mocked(fetch).mock.lastCall?.[1]?.body));
	expect(sent).toMatchObject({ action: 'deleteDraft', worksite: 'first' });
});
