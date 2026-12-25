/**
 * Start-up, the passphrase, Restore and Erase in the real app.
 *
 *   npm run check:app -- start-up [--save <file>]
 *
 * Four launches on one synthetic database: create it, change the passphrase, restore a backup and
 * erase, then open what is left. Each launch types a wrong passphrase first and has to stay
 * locked. Restore goes through the app's command, because its screen opens the system's file
 * dialog; everything else is typed and clicked.
 *
 * The check fails if a step answers anything else than it should, if a database file in the folder
 * is readable without a passphrase, or if the diagnostics log holds a passphrase, a name or a path.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

// Synthetic, for a database that exists only while the check runs.
const FIRST = 'synthetic first passphrase';
const NEXT = 'synthetic next passphrase';

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, click, frame, waitFor } = check;
	const { step, backup, first, next } = config;
	const find = (selector) => document.querySelector(selector);
	const must = (truth, what) => {
		if (!truth) throw new Error(`${step}: ${what}`);
	};
	const type = (selector, value) => {
		const input = find(selector);
		input.value = value;
		input.dispatchEvent(new Event('input', { bubbles: true }));
	};
	const button = (name) =>
		[...document.querySelectorAll('button')].findLast((one) => one.textContent.trim() === name);
	const press = async (name) =>
		click(
			await waitFor(`the ${name} button`, () => button(name)?.disabled === false && button(name))
		);

	/** Types into the start-up screen, and answers its error, or '' once the app is open. */
	async function start(passphrase, confirm) {
		await waitFor('the passphrase field', () => find('#boot-passphrase:enabled'));
		type('#boot-passphrase', passphrase);
		if (confirm !== undefined) type('#boot-confirm', confirm);
		find('#boot-passphrase').form.requestSubmit();
		// Lets the last answer leave the screen first.
		await frame();
		await waitFor(
			'the app to open or refuse',
			() => !find('#boot-passphrase') || (find('#boot-error') && find('#boot-passphrase:enabled'))
		);
		return find('#boot-error')?.textContent.trim() ?? '';
	}
	const names = async () => (await api('loadDataset')).workers.map((worker) => worker.name).sort();
	const addWorker = (name) =>
		api('createWorker', {
			name,
			email: '',
			phone: '',
			assessment: 'Unassessed',
			attributes: {},
			agitations: [],
			languages: [],
			relationships: [],
			notes: []
		});
	const restore = (sourcePassphrase) => api('restore', { path: backup, sourcePassphrase });

	const boot = await api('bootStatus');
	// The page was loaded again half-way through this launch.
	const again = boot.state === 'open';

	if (step === 'create') {
		must(boot.firstRun, 'the database already exists');
		must(await start(first, 'something else'), 'a wrong confirmation was accepted');
		must((await start(first, first)) === '', 'the database was not created');
		await api('createWorksite', {});
		// So a Worker needs no answers.
		await api('saveAttributes', []);
		await addWorker('Synthetic Before');
		await api('backUp', { path: backup });
		return { workers: await names() };
	}

	if (step === 'change passphrase') {
		if (!again) {
			must(await start(next), 'a wrong passphrase was accepted');
			must((await api('bootStatus')).state === 'locked', 'a wrong passphrase opened the data');
			must((await start(first)) === '', 'the passphrase was refused');
			location.assign('/settings');
			return undefined;
		}
		await press('Change passphrase');
		await waitFor('the dialog', () => find('#passphrase-current'));
		for (const current of [next, first]) {
			type('#passphrase-current', current);
			type('#passphrase-next', next);
			type('#passphrase-confirm', next);
			find('#passphrase-current').form.requestSubmit();
			if (current !== first) {
				await waitFor('the refusal', () => find('#passphrase-error'));
				await waitFor('the fields', () => find('#passphrase-current:enabled'));
			}
		}
		await waitFor('the receipt', () => find('[role="dialog"]')?.textContent.includes('.sqlite'));
		return { workers: await names() };
	}

	if (step === 'restore and erase') {
		if (!again) {
			must(await start(first), 'the old passphrase was accepted');
			must((await start(next)) === '', 'the new passphrase was refused');
			await addWorker('Synthetic After');
			const refused = await restore('not the passphrase').catch((error) => error.message);
			must(String(refused).includes('boot_wrong_key'), `a wrong Restore answered ${refused}`);
			must((await names()).length === 2, 'a refused Restore changed the data');
			// The backup keeps the passphrase it was made with.
			const { safetyCopyPath } = await restore(first);
			must(safetyCopyPath.includes('.pre-restore-'), 'Restore named no safety copy');
			location.assign('/settings');
			return undefined;
		}
		const restored = await names();
		await press('Erase all data…');
		await waitFor('the dialog', () => find('#erase-confirmation'));
		type('#erase-confirmation', 'erase');
		await press('Erase everything');
		await waitFor('the receipt', () =>
			find('[role="alertdialog"]')?.textContent.includes('.pre-erase-')
		);
		return { restored };
	}

	must(await start(first), 'the old passphrase was accepted');
	must((await start(next)) === '', 'the new passphrase was refused after Restore and Erase');
	return { worksites: (await api('loadDataset')).worksites.length, log: await api('readLogs') };
}

export async function run(app) {
	const database = app.database('start-up');
	const folder = dirname(database);
	const config = { backup: join(folder, 'backup.sqlite'), first: FIRST, next: NEXT };
	const launch = (step) => app.launch({ database, config: { ...config, step } });
	const must = (found, expected, what) => {
		if (JSON.stringify(found) !== JSON.stringify(expected)) {
			throw new Error(`${what}: ${JSON.stringify(found)}, not ${JSON.stringify(expected)}`);
		}
	};

	must((await launch('create')).workers, ['Synthetic Before'], 'Workers after creating');
	must((await launch('change passphrase')).workers, ['Synthetic Before'], 'Workers after changing');
	must((await launch('restore and erase')).restored, ['Synthetic Before'], 'Workers after Restore');
	const { worksites, log } = await launch('open what is left');
	must(worksites, 0, 'Worksites after Erase');

	const lines = log.lines.join('\n');
	for (const action of ['createData', 'unlock', 'changePassphrase', 'restore', 'erase']) {
		if (!lines.includes(`name=${action}\n`)) throw new Error(`The log has no ${action}.`);
	}
	for (const secret of ['passphrase', 'Synthetic', folder]) {
		if (lines.includes(secret)) throw new Error('The log holds a passphrase, a name or a path.');
	}

	const files = readdirSync(folder).filter((name) => name.endsWith('.sqlite'));
	for (const name of files) {
		if (readFileSync(join(folder, name)).subarray(0, 15).toString() === 'SQLite format 3') {
			throw new Error(`${name} is not encrypted.`);
		}
	}
	return { passed: true, encryptedFiles: files.length, logLines: log.lines.length };
}
