/**
 * Where the Mapping draws everything, in the real app.
 *
 *   npm run check:app -- map --database <folder> [--save <file>] [--compare <file>]
 *
 * The app creates one synthetic Worksite and is then started once each on a Free, a Grouped
 * and a Sub-grouped map. `layout` holds the box of every dot, name, region, heading and
 * Relationship path, named by what it shows, so two commits can be compared on one Mac.
 * Each map's console errors are recorded, and a change in how many there are fails
 * `--compare` too.
 *
 * The layout follows the Workers' ids, which are new in every seeded database. So two runs
 * compare only on one database: the first run with `--database` seeds it and keeps it in that
 * folder, and later runs copy it from there. The folder holds only synthetic data.
 */
import { cpSync, existsSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

// Marks a folder this check seeded, so it never takes any other database.
const MARKER = 'synthetic-map-check';

// Synthetic, for databases that exist only while the check runs.
const PASSPHRASE = 'synthetic check passphrase';

const MAPS = [
	['free', '/mapping'],
	['grouped', '/mapping?group=department'],
	['sub-grouped', '/mapping?group=department&sub=role']
];

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, requireVisible, sleep, waitFor } = check;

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
		location.assign(config.url);
		return undefined;
	}

	const surface = await waitFor('the map', () =>
		document.querySelector(
			'[data-testid="relationship-map-surface"][data-scene-ready="true"][data-camera-idle="true"]'
		)
	);
	await waitFor('the start-up screen to leave', () => !document.querySelector('#splash'));
	await document.fonts.ready;

	const box = (element) => {
		const { x, y, width, height } = element.getBoundingClientRect();
		return { x, y, width, height };
	};

	function read() {
		// Worker and Relationship ids differ from one run to the next; what they show does not.
		const nameOf = new Map(
			[...surface.querySelectorAll('g[data-node-id]')].map((node) => [
				node.dataset.nodeId,
				node.getAttribute('aria-label').split(',')[0]
			])
		);
		const layout = {};
		const put = (name, value) => {
			let key = name;
			for (let n = 2; key in layout; n += 1) key = `${name} (${n})`;
			layout[key] = value;
		};
		for (const dot of surface.querySelectorAll('circle[data-hit-for]')) {
			put(`dot ${nameOf.get(dot.dataset.hitFor)}`, box(dot));
		}
		for (const label of surface.querySelectorAll('text[data-node-label]')) {
			put(`name ${nameOf.get(label.dataset.nodeLabel)}`, box(label));
		}
		for (const region of surface.querySelectorAll('[data-group-hull]')) {
			put(`region ${region.getAttribute('data-group-hull')}`, box(region));
		}
		for (const heading of surface.querySelectorAll('text[data-region-label]')) {
			put(`heading ${heading.getAttribute('data-region-label')}`, box(heading));
		}
		// A path is named by the two dots it joins, and measured by its box and its middle.
		const dots = [...surface.querySelectorAll('circle[data-hit-for]')].map((dot) => ({
			name: nameOf.get(dot.dataset.hitFor),
			x: Number(dot.getAttribute('cx')),
			y: Number(dot.getAttribute('cy'))
		}));
		const nearest = ({ x, y }) =>
			dots.reduce((best, dot) =>
				Math.hypot(dot.x - x, dot.y - y) < Math.hypot(best.x - x, best.y - y) ? dot : best
			).name;
		for (const path of surface.querySelectorAll('path[data-tie-id]')) {
			const length = path.getTotalLength();
			const ends = [path.getPointAtLength(0), path.getPointAtLength(length)].map(nearest);
			const name = `path ${ends.sort().join(' - ')}`;
			const middle = path.getPointAtLength(length / 2).matrixTransform(path.getScreenCTM());
			put(name, box(path));
			put(`${name} middle`, { x: middle.x, y: middle.y, width: 0, height: 0 });
		}
		return layout;
	}

	// Ready can be a frame or two ahead of the last heading and name: read until it holds still.
	let previous = '';
	let layout = read();
	for (let tries = 0; JSON.stringify(layout) !== previous; tries += 1) {
		if (tries === 40) throw new Error('The map never stopped moving.');
		previous = JSON.stringify(layout);
		await sleep(500);
		requireVisible();
		layout = read();
	}
	return { layout, errors };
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
	for (const [name, url] of MAPS) {
		process.stderr.write(`map: ${name}\n`);
		const result = await app.launch({
			database: app.copyDatabase(seeded, name),
			config: { passphrase: PASSPHRASE, step: 'measure', url }
		});
		const entries = Object.entries(result.layout);
		for (const [shown, box] of entries) layout[`${name} ${shown}`] = box;
		// Times ten, so one error more or fewer is over the 1 px that `--compare` allows.
		layout[`${name} console errors`] = {
			x: result.errors.length * 10,
			y: 0,
			width: 0,
			height: 0
		};
		maps.push({ map: name, url, boxes: entries.length, consoleErrors: result.errors });
	}
	return { maps, layout };
}
