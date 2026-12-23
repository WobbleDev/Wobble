/**
 * That Isolate hands back the view it was entered from, in the real app.
 *
 *   npm run check:app -- isolate [--database <folder>] [--save <file>] [--compare <file>]
 *
 * The app creates one synthetic Worksite and is then started once with Reduce motion off and
 * once with it on. Each time it selects a Worker who has Relationships, zooms in twice so the
 * view to come back to is not the plain fit, and records every dot before Isolate, in Isolate
 * and after leaving it. The check fails if a dot comes back more than 1 px from where it was,
 * or if Isolate did not move the camera. `layout` holds the three readings, so `--compare`
 * also catches an Isolate view that differs between two commits. A change in how many console
 * errors there are fails `--compare` too.
 *
 * The layout follows the Workers' ids, which are new in every seeded database. So two runs
 * compare only on one database: the first run with `--database` seeds it and keeps it in that
 * folder, and later runs copy it from there. The folder holds only synthetic data.
 */
import { cpSync, existsSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

// Marks a folder this check seeded, so it never takes any other database.
const MARKER = 'synthetic-isolate-check';

// Synthetic, for databases that exist only while the check runs.
const PASSPHRASE = 'synthetic check passphrase';

/** Has Relationships to three others, so Isolate draws a part of the map. */
const SELECTED = 'Synthetic Worker 10';

const MOTION = ['full', 'reduce'];

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, click, requireVisible, sleep, waitFor } = check;

	// From the first point a check runs: the map is drawn well after this.
	const errors = [];
	const logError = console.error.bind(console);
	console.error = (...args) => {
		errors.push(args.map(String).join(' '));
		logError(...args);
	};
	window.addEventListener('error', (event) => errors.push(String(event.message)));
	window.addEventListener('unhandledrejection', (event) => errors.push(String(event.reason)));

	const boot = await api('GET', '/api/boot-status');
	const passphrase = config.passphrase;

	async function seed() {
		await api('POST', '/api/boot-create', { passphrase, confirm: passphrase });
		const { worksite } = await api('POST', '/api/worksite', {});
		const definitions = [
			['department', 'Department', ['Front of House', 'Back of House', 'Dock']],
			['role', 'Role', ['Lead', 'Crew']]
		].map(([id, name, values]) => ({
			id,
			name,
			kind: 'category',
			options: values.map((value) => ({ id: `${id}~${value}`, value }))
		}));
		await api('PUT', '/api/attributes', definitions, worksite.id);
		const [department, role] = definitions;
		const assessments = ['Unassessed', 'Supporter', 'Leader'];
		const ids = [];
		for (let index = 0; index < 24; index += 1) {
			const number = String(index + 1).padStart(2, '0');
			// A chain inside each Department, and every fifth Worker tied across two of them.
			const partners = [index - 3, index % 5 === 4 ? index - 1 : -1].filter((at) => at >= 0);
			const { worker } = await api(
				'POST',
				'/api/workers',
				{
					name:
						index % 7 === 6
							? `Synthetic Coordinator With A Long Name ${number}`
							: `Synthetic Worker ${number}`,
					email: `worker${number}@example.test`,
					phone: '',
					assessment: assessments[index % assessments.length],
					attributes: {
						department: department.options[index % 3].id,
						role: role.options[Math.floor(index / 3) % 2].id
					},
					agitations: [],
					languages: [],
					relationships: partners.map((at) => ids[at]),
					notes: []
				},
				worksite.id
			);
			ids.push(worker.id);
		}
		return { seeded: ids.length };
	}

	if (boot.state === 'locked') {
		if (config.step === 'seed') return seed();
		await api('POST', '/api/boot-unlock', { passphrase });
		// Saved before the map loads, so its first frame already follows it.
		await api('PUT', '/api/settings', { reduceMotion: config.motion });
		location.assign('/mapping');
		return undefined;
	}

	const find = (selector) => document.querySelector(selector);
	const surface = () =>
		find(
			'[data-testid="relationship-map-surface"][data-scene-ready="true"][data-camera-idle="true"]'
		);
	await waitFor('the map', surface);
	await waitFor('the start-up screen to leave', () => !find('#splash'));
	await waitFor(
		`Reduce motion to be ${config.motion}`,
		() => document.documentElement.dataset.motion === config.motion
	);
	await document.fonts.ready;

	/** Every drawn dot's box, by the Worker's name. */
	function read() {
		const dots = {};
		for (const node of surface()?.querySelectorAll('g[data-node-id]') ?? []) {
			const dot = node.querySelector('circle[data-hit-for]');
			if (!dot) continue;
			const { x, y, width, height } = dot.getBoundingClientRect();
			dots[node.getAttribute('aria-label').split(',')[0]] = { x, y, width, height };
		}
		return dots;
	}

	/**
	 * The dots once the map is ready and has held still. The wait first is longer than any
	 * glide or fade, so a move that starts a few frames after its click is not read as rest.
	 */
	async function still(what) {
		await sleep(1500);
		await waitFor(what, surface);
		let previous = '';
		let dots = read();
		for (let tries = 0; JSON.stringify(dots) !== previous; tries += 1) {
			if (tries === 40) throw new Error(`The map never stopped moving: ${what}.`);
			previous = JSON.stringify(dots);
			await sleep(500);
			requireVisible();
			dots = read();
		}
		if (!Object.keys(dots).length) throw new Error(`No dots are drawn: ${what}.`);
		return dots;
	}

	await still('the first map');
	const node = await waitFor(`the dot of ${config.selected}`, () =>
		[...document.querySelectorAll('g[data-node-id]')].find((candidate) =>
			candidate.getAttribute('aria-label').startsWith(`${config.selected},`)
		)
	);
	click(node);
	const isolate = () =>
		[
			...document.querySelectorAll('[data-testid="relationship-map-canvas"] button[aria-pressed]')
		].find((button) => button.textContent.trim() === 'Isolate');
	await waitFor('the Isolate button on the card', isolate);
	// The card may nudge the selected Worker clear of itself; that comes before the zoom.
	await still('the card');
	for (let step = 0; step < 2; step += 1) {
		click(await waitFor('Zoom in', () => find('button[aria-label="Zoom in"]')));
		await still('the zoom');
	}

	const before = await still('the view before Isolate');
	click(isolate());
	await waitFor('Isolate to be on', () => isolate()?.getAttribute('aria-pressed') === 'true');
	const isolated = await still('Isolate');
	click(isolate());
	await waitFor('Isolate to be off', () => isolate()?.getAttribute('aria-pressed') === 'false');
	const after = await still('the view after Isolate');

	return { readings: { before, isolated, after }, errors };
}

const moved = (from, to) =>
	!from || !to || ['x', 'y', 'width', 'height'].some((side) => Math.abs(from[side] - to[side]) > 1);

/** What is wrong with one launch's three readings, if anything. */
function faults({ before, isolated, after }) {
	const found = [];
	const names = new Set([...Object.keys(before), ...Object.keys(after)]);
	const lost = [...names].filter((name) => moved(before[name], after[name]));
	if (lost.length) found.push(`did not come back after Isolate: ${lost.join(', ')}`);
	const travelled = Object.keys(isolated).some(
		(name) => before[name] && moved(before[name], isolated[name])
	);
	if (!travelled) found.push('Isolate did not move the camera');
	return found;
}

export async function run(app) {
	const kept = app.options.database && resolve(app.options.database);
	const reused = Boolean(kept) && existsSync(kept);
	if (reused && !existsSync(join(kept, MARKER))) {
		throw new Error(`${kept} was not made by this check.`);
	}
	if (app.options.compare && !reused) {
		throw new Error('--compare needs the --database folder of the saved run.');
	}
	const seeded = app.database('seed');
	if (reused) {
		cpSync(kept, dirname(seeded), { recursive: true });
	} else {
		await app.launch({ database: seeded, config: { passphrase: PASSPHRASE, step: 'seed' } });
		if (kept) {
			cpSync(dirname(seeded), kept, { recursive: true });
			writeFileSync(join(kept, MARKER), '');
		}
	}

	const maps = [];
	const layout = {};
	const failed = [];
	for (const motion of MOTION) {
		process.stderr.write(`isolate: Reduce motion ${motion}\n`);
		const { readings, errors } = await app.launch({
			database: app.copyDatabase(seeded, motion),
			config: { passphrase: PASSPHRASE, step: 'measure', motion, selected: SELECTED }
		});
		for (const [reading, dots] of Object.entries(readings)) {
			for (const [name, box] of Object.entries(dots)) {
				layout[`${motion} ${reading} ${name}`] = box;
			}
		}
		// Times ten, so one error more or fewer is over the 1 px that `--compare` allows.
		layout[`${motion} console errors`] = { x: errors.length * 10, y: 0, width: 0, height: 0 };
		maps.push({
			map: motion,
			boxes: Object.fromEntries(
				Object.entries(readings).map(([reading, dots]) => [reading, Object.keys(dots).length])
			),
			consoleErrors: errors
		});
		failed.push(...faults(readings).map((fault) => `Reduce motion ${motion}: ${fault}`));
	}
	if (failed.length) throw new Error(`${failed.join('. ')}.`);
	return { maps, layout };
}
