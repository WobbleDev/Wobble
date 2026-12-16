import { it, expect, vi } from 'vitest';
import { ApiError } from '#lib/client/api-error.ts';
import { createSyncControls } from './sync-controls.svelte.ts';

function controls() {
	const action = vi.fn(),
		activate = vi.fn();
	const form = createSyncControls({ account: vi.fn(), action, activate, reload: vi.fn() });
	return { form, action, activate };
}
const join = {
	action: 'join',
	ticket: 'wobble-invite://aabb',
	replace: false,
	consent: 'direct_arti'
} as const;
it('rejects incomplete or malformed invite codes locally', async () => {
	const { form, action } = controls();
	for (const ticket of ['', 'wobble-invite://abc', 'wobble-invite://xyz', 'https://example.test']) {
		await form.run({ ...join, ticket });
		expect(form.error).toContain('whole code');
	}
	expect(action).not.toHaveBeenCalled();
});
it.each([
	['email_unverified', 'Verify'],
	['email_mismatch', 'received'],
	['sync_invite_revoked', 'Access changed'],
	['sync_invite_expired', 'expired']
])('explains %s without echoing server details', async (code, copy) => {
	const { action, form } = controls();
	action.mockRejectedValue(new ApiError(409, 'internal detail', code));
	await form.run(join);
	expect(form.error).toContain(copy);
	expect(form.error).not.toContain('internal detail');
	expect(form.busy).toBe(false);
});
it('waits for approval before activating the joined Worksite', async () => {
	const { action, form, activate } = controls();
	action
		.mockResolvedValueOnce({ pending: true })
		.mockResolvedValueOnce({ pending: false, worksiteId: 'joined' });
	await form.run(join);
	expect(form.submitted).toBe(join.ticket);
	expect(activate).not.toHaveBeenCalled();
	await form.run(join);
	expect(activate).toHaveBeenCalledWith('joined');
	expect(form.submitted).toBe('');
});

it('previews the ticket transport locally and binds consent to that code', () => {
	const { form, action } = controls();
	const direct = form.joinPrompt('wobble-invite://01aa', false);
	expect(direct?.body).toContain('Tor');
	expect(direct?.command.consent).toBe('direct_arti');
	const cloud = form.joinPrompt('wobble-invite://02bb', true);
	expect(cloud?.body).toContain('Dropbox');
	expect(cloud?.command).toMatchObject({
		consent: 'always_available_dropbox',
		replace: true,
		ticket: 'wobble-invite://02bb'
	});
	expect(form.joinPrompt('wobble-invite://ff', false)).toBeUndefined();
	expect(action).not.toHaveBeenCalled();
});
