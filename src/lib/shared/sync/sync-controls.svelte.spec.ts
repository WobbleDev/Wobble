import { it, expect, vi } from 'vitest';
// eslint-disable-next-line no-restricted-imports
import { ApiError } from '#lib/client/api-error.ts';
import type { SyncAccount } from '#lib/client/generated/SyncAccount.ts';
import { createSyncControls } from './sync-controls.svelte.ts';

const account: SyncAccount = {
	configured: true,
	accountId: null,
	email: null,
	deviceName: null,
	worksites: []
};
function controls(accountValue: SyncAccount = account) {
	const action = vi.fn(),
		activate = vi.fn(),
		reload = vi.fn();
	const form = createSyncControls({
		account: vi.fn().mockResolvedValue(accountValue),
		action,
		activate,
		reload
	});
	return { form, action, activate, reload };
}
const join = {
	action: 'join',
	consent: 'direct_arti',
	ticket: 'wobble-invite://aabb',
	replace: false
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
	['sync_invite_expired', 'expired'],
	['sync_unsupported_schema_version', 'Update Wobble on this device']
])('explains %s without echoing server details', async (code, copy) => {
	const { action, form } = controls();
	action.mockRejectedValue(new ApiError('internal detail', code));
	await form.run(join);
	expect(form.error).toContain(copy);
	expect(form.error).not.toContain('internal detail');
	expect(form.busy).toBe(false);
});
it('waits for approval, shows the safety number and activates once approved', async () => {
	const { action, form, activate } = controls();
	action
		.mockResolvedValueOnce({ pending: true, safetyNumber: '123 456' })
		.mockResolvedValueOnce({ pending: false, worksiteId: 'joined' });
	await form.run(join);
	expect(form.submitted).toBe(join.ticket);
	expect(form.safetyNumber).toBe('123 456');
	expect(activate).not.toHaveBeenCalled();
	await form.run(join);
	expect(activate).toHaveBeenCalledWith('joined');
	expect(form.submitted).toBe('');
});
it('inspects a ticket locally and keeps its preview', async () => {
	const { action, form } = controls();
	action.mockResolvedValueOnce({
		preview: {
			mode: 'direct_arti',
			worksiteName: 'Kitchen',
			inviterName: 'Sam’s laptop',
			expiresAt: 100,
			expired: false
		}
	});
	await form.inspect(join.ticket);
	expect(action).toHaveBeenCalledWith({ action: 'inspect', ticket: join.ticket });
	expect(form.preview?.worksiteName).toBe('Kitchen');
});
it('links Dropbox before enabling and halts if OAuth fails', async () => {
	const { action, form } = controls();
	action.mockRejectedValueOnce(new ApiError('oauth', 'sync_unavailable'));
	await form.linkAndEnable();
	expect(action).toHaveBeenCalledTimes(1);
	expect(action).toHaveBeenCalledWith({ action: 'link' });
	expect(form.error).toContain('Couldn’t sync');
	action.mockReset().mockResolvedValue({});
	await form.linkAndEnable();
	expect(action.mock.calls.map(([command]) => command.action)).toEqual(['link', 'enable']);
});
it('links Dropbox before joining when a Dropbox ticket needs an account', async () => {
	const { action, form } = controls();
	action
		.mockResolvedValueOnce({})
		.mockResolvedValueOnce({ pending: true, safetyNumber: '111 222' });
	await form.linkAndJoin(join.ticket, false);
	expect(action.mock.calls.map(([command]) => command.action)).toEqual(['link', 'join']);
	expect(form.safetyNumber).toBe('111 222');
});
it('renames this computer and rejects a failed rename without throwing', async () => {
	const { action, form } = controls();
	action.mockResolvedValueOnce({});
	expect(await form.renameDevice('Kitchen laptop')).toBe(true);
	expect(action).toHaveBeenCalledWith({ action: 'renameDevice', name: 'Kitchen laptop' });
	action.mockRejectedValueOnce({ code: 'sync_invalid_device_name' });
	expect(await form.renameDevice('')).toBe(false);
	expect(form.error).toContain('Could not rename');
});
it('uses injected clock hooks for invite countdowns', () => {
	let current = 100_000;
	let fireTick = () => {};
	const form = createSyncControls({
		account: vi.fn().mockResolvedValue(account),
		action: vi.fn(),
		activate: vi.fn(),
		reload: vi.fn(),
		now: () => current,
		subscribeTick: (tick) => {
			fireTick = tick;
			return () => {};
		}
	});
	const stop = form.start();
	expect(form.remaining(165)).toBe('Expires in 00:01:05');
	current = 165_000;
	fireTick();
	expect(form.remaining(165)).toBe('This invitation expired. Ask for a new code.');
	stop();
});

it('ignores late join success and failure after clearJoinState', async () => {
	const { action, form, activate, reload } = controls();
	let rejectJoin!: (reason?: unknown) => void;
	action.mockImplementationOnce(
		() =>
			new Promise((_, reject) => {
				rejectJoin = reject;
			})
	);
	const first = form.run(join);
	form.clearJoinState();
	rejectJoin(new ApiError('late failure', 'sync_unavailable'));
	await first;
	expect(form.error).toBe('');
	expect(form.submitted).toBe('');
	expect(reload).not.toHaveBeenCalled();

	let resolveJoin!: (value: unknown) => void;
	action.mockImplementationOnce(
		() =>
			new Promise((resolve) => {
				resolveJoin = resolve;
			})
	);
	const second = form.run(join);
	form.clearJoinState();
	resolveJoin({ pending: false, worksiteId: 'ws-stale' });
	await second;
	expect(activate).not.toHaveBeenCalled();
	expect(form.submitted).toBe('');
	expect(form.busy).toBe(false);
});
