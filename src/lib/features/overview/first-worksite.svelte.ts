export type FirstWorksiteHost = {
	create: () => Promise<void>;
	navigate: () => Promise<void>;
	createFailedText: () => string;
};

/**
 * Creating the install's first Worksite from the empty shell, then opening the
 * Overview with its setup dialog. Keeps creation and navigation distinct so a
 * navigation failure after creation offers "Continue setup" without calling
 * create a second time.
 */
export function createFirstWorksiteSetup(host: FirstWorksiteHost) {
	let creating = $state(false);
	let navigating = $state(false);
	let created = $state(false);
	let error = $state('');

	async function continueSetup(): Promise<void> {
		if (navigating || creating) return;
		navigating = true;
		error = '';
		try {
			await host.navigate();
		} catch (caught) {
			error = caught instanceof Error ? caught.message : host.createFailedText();
		} finally {
			navigating = false;
		}
	}

	async function create(): Promise<void> {
		if (creating || navigating) return;
		if (created) {
			await continueSetup();
			return;
		}

		creating = true;
		error = '';
		try {
			await host.create();
			created = true;
		} catch (caught) {
			error = caught instanceof Error ? caught.message : host.createFailedText();
			creating = false;
			return;
		}
		creating = false;
		await continueSetup();
	}

	return {
		get creating() {
			return creating;
		},
		get navigating() {
			return navigating;
		},
		get created() {
			return created;
		},
		get error() {
			return error;
		},
		create,
		continueSetup
	};
}
