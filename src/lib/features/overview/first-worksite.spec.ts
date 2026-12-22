import { describe, expect, it, vi } from 'vitest';
import { createFirstWorksiteSetup } from './first-worksite.svelte.ts';

describe('createFirstWorksiteSetup', () => {
	it('does not call create a second time when navigation fails after creation', async () => {
		const create = vi.fn(async () => {});
		const navigate = vi
			.fn<() => Promise<void>>()
			.mockRejectedValueOnce(new Error('nav failed'))
			.mockResolvedValueOnce();
		const setup = createFirstWorksiteSetup({
			create,
			navigate,
			createFailedText: () => 'Could not create the worksite.'
		});

		await setup.create();
		expect(create).toHaveBeenCalledTimes(1);
		expect(navigate).toHaveBeenCalledTimes(1);
		expect(setup.created).toBe(true);
		expect(setup.error).toBe('nav failed');

		await setup.continueSetup();
		expect(create).toHaveBeenCalledTimes(1);
		expect(navigate).toHaveBeenCalledTimes(2);
		expect(setup.error).toBe('');
	});

	it('ignores duplicate create clicks while a request is in flight', async () => {
		let finish: () => void = () => {};
		const create = vi.fn(
			() =>
				new Promise<void>((resolve) => {
					finish = resolve;
				})
		);
		const navigate = vi.fn(async () => {});
		const setup = createFirstWorksiteSetup({
			create,
			navigate,
			createFailedText: () => 'Could not create the worksite.'
		});

		const first = setup.create();
		const second = setup.create();
		finish();
		await Promise.all([first, second]);

		expect(create).toHaveBeenCalledTimes(1);
		expect(navigate).toHaveBeenCalledTimes(1);
	});
});
