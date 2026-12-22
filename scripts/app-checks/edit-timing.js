/**
 * How long an Assessment edit takes to appear on the Workers table, in the real app.
 *
 *   npm run check:app -- edit-timing [--sizes 50,500,2000] [--cold 10] [--warm 40]
 *
 * For each Worksite size the app creates a synthetic Worksite, which is then measured with Sync
 * off and on (Dropbox mode with no account, so nothing goes over the network).
 *
 * A sample starts at the click on the new Assessment in the cell's menu and ends after the
 * first frame that shows it. A cold sample is the first edit after the app has started and
 * unlocked, so there is one per launch; the warm samples are later edits in one launch. Both
 * are split into the parts in `PARTS`, in milliseconds.
 *
 * `core` times the same two requests in Rust on a copy of the same database, and `decode` times
 * reading the same dataset reply in Node, whose engine is not the web view's.
 */
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

export const examples = ['app_check_db'];

// Synthetic, for databases that exist only while the check runs.
const PASSPHRASE = 'synthetic check passphrase';

/** The parts of a sample, in order. `total` is their sum. */
const PARTS = [
	'commitToEditRequest',
	'editRequest',
	'editReplyToDatasetRequest',
	'datasetRequest',
	'datasetReplyToFrame',
	'total'
];

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, click, firstFrame, frame, requests, requireVisible, sleep, waitFor } = check;
	const boot = await api('GET', '/api/boot-status');
	const passphrase = config.passphrase;

	async function seed() {
		await api('POST', '/api/boot-create', { passphrase, confirm: passphrase });
		const { worksite } = await api('POST', '/api/worksite', {});
		const add = (path, body) => api('POST', path, body, worksite.id);
		const { language } = await add('/api/languages', { name: 'Spanish' });
		const { agitation } = await add('/api/agitations', { text: 'Pay' });
		const definitions = [
			['department', 'Department', 'category', ['Front of House', 'Back of House']],
			['shifts', 'Shifts', 'tag', ['Dinner', 'Brunch', 'Lunch']],
			['area', 'Area', 'category', ['Kitchen', 'Bar', 'Floor', 'Dock']]
		].map(([id, name, kind, values]) => ({
			id,
			name,
			kind,
			options: values.map((value) => ({ id: `${id}~${value}`, value }))
		}));
		await api('PUT', '/api/attributes', definitions, worksite.id);
		const assessments = ['Unassessed', 'Supporter', 'Leader'];
		for (let index = 0; index < config.workers; index += 1) {
			const number = String(index + 1).padStart(4, '0');
			const answers = {};
			for (const { id, kind, options } of definitions) {
				const answer = options[index % options.length].id;
				answers[id] = kind === 'category' ? answer : [answer];
			}
			await add('/api/workers', {
				name: `Synthetic Worker ${number}`,
				email: `worker${number}@example.test`,
				phone: '',
				assessment: assessments[index % assessments.length],
				attributes: answers,
				agitations: index % 2 ? [agitation.id] : [],
				languages: index % 3 ? [] : [language.id],
				relationships: [],
				notes: []
			});
		}
		return { seeded: config.workers };
	}

	if (boot.state === 'locked') {
		if (config.step === 'seed') return seed();
		await api('POST', '/api/boot-unlock', { passphrase });
		location.assign('/workers');
		return undefined;
	}

	const firstRow = await waitFor(
		'the Workers table',
		() => !document.querySelector('#splash') && document.querySelector('tbody tr[data-worker-id]')
	);
	const workerId = firstRow.dataset.workerId;
	const cell = () =>
		document.querySelector(
			`tbody tr[data-worker-id="${workerId}"] td[data-column-id="assessment"]`
		);
	const shown = () => cell()?.querySelector('[data-cell-text]')?.textContent.trim();
	// Let the page's entrance animations finish.
	await sleep(1500);
	requireVisible();

	const box = (element) => {
		const { x, y, width, height } = element.getBoundingClientRect();
		return { x, y, width, height };
	};
	const layout = {};
	document.querySelectorAll('thead th').forEach((header, index) => {
		layout[`header-${index}`] = box(header);
	});
	[...document.querySelectorAll('tbody tr[data-worker-id]')].slice(0, 3).forEach((row, index) => {
		layout[`row-${index}`] = box(row);
	});

	const samples = [];
	for (let edit = 0; edit <= config.warm; edit += 1) {
		const before = shown();
		click(cell().querySelector('button'));
		const option = await waitFor('the Assessment menu', () =>
			[...document.querySelectorAll('[role="menuitemradio"]')].find(
				(item) =>
					item.getAttribute('aria-checked') === 'false' && item.textContent.trim() !== before
			)
		);
		const after = option.textContent.trim();
		// Let the menu finish opening.
		await sleep(300);
		await frame();

		const start = performance.now();
		click(option);
		const end = await firstFrame('the edit to appear', () => shown() === after);

		const sent = requests.filter((request) => request.sent >= start);
		const save = sent.find((request) => request.method === 'PATCH');
		const reload = sent.find((request) => request.path === '/api/dataset');
		if (!save?.replied || !reload?.replied) {
			throw new Error('The edit appeared without the two requests this check times.');
		}
		samples.push({
			commitToEditRequest: save.sent - start,
			editRequest: save.replied - save.sent,
			editReplyToDatasetRequest: reload.sent - save.replied,
			datasetRequest: reload.replied - reload.sent,
			datasetReplyToFrame: end - reload.replied,
			total: end - start
		});
		await waitFor('the menu to close', () => !document.querySelector('[role="menu"]'));
		await sleep(300);
	}
	return { samples, layout };
}

const round = (value) => Math.round(value * 10) / 10;

/** Count, median and 95th percentile (nearest rank) of some milliseconds. */
function summary(values) {
	const sorted = [...values].sort((a, b) => a - b);
	const middle = sorted.length / 2;
	const median =
		sorted.length % 2 ? sorted[Math.floor(middle)] : (sorted[middle - 1] + sorted[middle]) / 2;
	return {
		n: sorted.length,
		median: round(median),
		p95: round(sorted[Math.ceil(sorted.length * 0.95) - 1])
	};
}

const parts = (samples) =>
	Object.fromEntries(PARTS.map((part) => [part, summary(samples.map((sample) => sample[part]))]));

/** What the page does to a dataset reply before it can show it: parse, re-wrap, decode. */
async function decodeTiming(replyFile) {
	// Through Vite, which the app's modules expect (`import.meta.env`).
	const { runnerImport } = await import('vite');
	const { module } = await runnerImport(
		fileURLToPath(new URL('../../src/lib/client/dataset-api.ts', import.meta.url)),
		{ configFile: false, logLevel: 'error' }
	);
	const text = readFileSync(replyFile, 'utf8');
	const times = [];
	for (let run = 0; run < 40; run += 1) {
		const start = performance.now();
		// Tauri parses the reply, and the client's transport turns its body back into a
		// `Response`, which is parsed again.
		const body = JSON.stringify(JSON.parse(text).body);
		module.decodeWorksiteDataset(JSON.parse(body));
		times.push(performance.now() - start);
	}
	return { replyBytes: Buffer.byteLength(text), ...summary(times) };
}

function count(value, name) {
	const number = Number(value);
	if (!Number.isInteger(number) || number < 1) {
		throw new Error(`--${name} takes whole numbers of at least 1.`);
	}
	return number;
}

export async function run(app) {
	const sizes = (app.options.sizes ?? '50,500,2000').split(',').map((size) => count(size, 'sizes'));
	const cold = count(app.options.cold ?? 10, 'cold');
	const warm = count(app.options.warm ?? 40, 'warm');
	const config = (rest) => ({ passphrase: PASSPHRASE, ...rest });
	const scenarios = [];
	const layout = {};

	for (const workers of sizes) {
		const seeded = app.database(`seed-${workers}`);
		process.stderr.write(`edit-timing: creating ${workers} Workers\n`);
		await app.launch({ database: seeded, config: config({ step: 'seed', workers }) });

		for (const sync of ['off', 'on']) {
			const database = app.copyDatabase(seeded, `${workers}-sync-${sync}`);
			if (sync === 'on') app.example('app_check_db', ['enable-sync', database, PASSPHRASE]);
			const forCore = app.copyDatabase(database, `${workers}-sync-${sync}-core`);

			process.stderr.write(`edit-timing: ${workers} Workers, Sync ${sync}\n`);
			const coldSamples = [];
			const warmSamples = [];
			for (let launch = 0; launch < cold; launch += 1) {
				const last = launch === cold - 1;
				const result = await app.launch({
					database,
					config: config({ step: 'measure', warm: last ? warm : 0 })
				});
				coldSamples.push(result.samples[0]);
				warmSamples.push(...result.samples.slice(1));
				if (launch === 0) {
					for (const [name, box] of Object.entries(result.layout)) {
						layout[`${workers}-${sync}-${name}`] = box;
					}
				}
			}

			const replyFile = `${forCore}.dataset-reply.json`;
			const core = app.example('app_check_db', ['time', forCore, PASSPHRASE, '40', replyFile]);
			scenarios.push({
				workers,
				sync,
				syncState: core.sync,
				cold: parts(coldSamples),
				warm: parts(warmSamples),
				core: { editRequest: summary(core.editMs), datasetRequest: summary(core.datasetMs) },
				decode: await decodeTiming(replyFile)
			});
		}
	}
	return { scenarios, layout };
}
