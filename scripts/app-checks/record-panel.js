/**
 * Where the Workers record card sits and where focus goes, in the real app.
 *
 *   npm run check:app -- record-panel [--save <file>] [--compare <file>]
 *
 * The app creates one synthetic Worksite and is then started once with Reduce motion off and
 * once with it on. Each time it opens a Worker's record from the table and reads the toolbar's
 * controls before and after, the card's box, and what is drawn just inside each edge of the
 * card. It then closes the record twice, with its Close button and with Escape, and reads
 * where focus landed.
 *
 * The check fails if a toolbar control moved by more than 1 px, if the card is not wholly
 * inside the window, if something else is drawn over an edge of it, or if focus does not come
 * back to the row. `layout` holds the boxes, so `--compare` also catches one that differs
 * between two commits. A change in how many console errors there are fails `--compare` too.
 * The table is sorted by name, so two commits compare without a kept database.
 */

// Synthetic, for databases that exist only while the check runs.
const PASSPHRASE = 'synthetic check passphrase';

const OPENED = 'Synthetic Worker 05';

const MOTION = ['full', 'reduce'];

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, click, requireVisible, sleep, waitFor } = check;

	// From the first point a check runs: the table is drawn well after this.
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
		// One Attribute, so the table and its filters are not the empty Worksite's.
		const department = {
			id: 'department',
			name: 'Department',
			kind: 'category',
			options: ['Front of House', 'Back of House'].map((value) => ({
				id: `department~${value}`,
				value
			}))
		};
		await api('PUT', '/api/attributes', [department], worksite.id);
		for (let index = 0; index < 12; index += 1) {
			const number = String(index + 1).padStart(2, '0');
			await api(
				'POST',
				'/api/workers',
				{
					name: `Synthetic Worker ${number}`,
					email: `worker${number}@example.test`,
					phone: '',
					assessment: 'Unassessed',
					attributes: { department: department.options[index % 2].id },
					agitations: [],
					languages: [],
					relationships: [],
					notes: []
				},
				worksite.id
			);
		}
		return { seeded: 12 };
	}

	if (boot.state === 'locked') {
		if (config.step === 'seed') return seed();
		await api('POST', '/api/boot-unlock', { passphrase });
		// Saved before the table loads, so its first card already follows it.
		await api('PUT', '/api/settings', { reduceMotion: config.motion });
		location.assign('/workers');
		return undefined;
	}

	const find = (selector) => document.querySelector(selector);
	const card = () => find('[data-testid="record-panel"]');
	const row = () =>
		[...document.querySelectorAll('tr[data-worker-id]')].find((candidate) =>
			candidate.querySelector('td[data-column-id="name"]')?.textContent.includes(config.opened)
		);

	await waitFor(`the row of ${config.opened}`, row);
	await waitFor('the start-up screen to leave', () => !find('#splash'));
	await waitFor(
		`Reduce motion to be ${config.motion}`,
		() => document.documentElement.dataset.motion === config.motion
	);
	await document.fonts.ready;

	const boxOf = (element) => {
		const { x, y, width, height } = element.getBoundingClientRect();
		return { x, y, width, height };
	};

	/** The box of every control in the Workers toolbar, and of its count. */
	function toolbar() {
		const controls = find('[data-testid="workers-toolbar"]')?.querySelectorAll(
			'button, input, select, a, [data-testid="worker-count"]'
		);
		const boxes = {};
		[...(controls ?? [])]
			.filter((control) => control.getClientRects().length)
			.forEach((control, index) => {
				const name =
					control.getAttribute('aria-label') ?? control.textContent.trim().replace(/\s+/g, ' ');
				boxes[`${index} ${name}`] = boxOf(control);
			});
		return boxes;
	}

	/** What `read` answers once it has held still for longer than the card's slide. */
	async function still(what, read) {
		await sleep(800);
		let previous = '';
		let value = read();
		for (let tries = 0; JSON.stringify(value) !== previous; tries += 1) {
			if (tries === 40) throw new Error(`It never stopped moving: ${what}.`);
			previous = JSON.stringify(value);
			await sleep(300);
			requireVisible();
			value = read();
		}
		return value;
	}

	/** Whether focus is in the opened Worker's row, after it has had time to move away again. */
	async function focusBackOnRow() {
		await waitFor('the card to leave', () => !card());
		const inRow = () => Boolean(row()?.contains(document.activeElement));
		try {
			await waitFor('focus on the row', inRow, 3_000);
		} catch (error) {
			if (error.message.startsWith('stop:')) throw error;
		}
		await sleep(800);
		const active = document.activeElement;
		return {
			onRow: inRow(),
			focused: `${active?.tagName} ${active?.getAttribute('data-column-id') ?? ''}`.trim()
		};
	}

	async function open() {
		click(row().querySelector('td[data-column-id="name"]'));
		await waitFor('the record card', card);
		return still('the card', () => boxOf(card()));
	}

	const closedToolbar = await still('the toolbar', toolbar);
	const cardBox = await open();
	const openToolbar = await still('the toolbar beside the card', toolbar);

	// 2 px in from the middle of each edge, clear of the rounded corners.
	const { x, y, width, height } = cardBox;
	const points = {
		top: [x + width / 2, y + 2],
		right: [x + width - 2, y + height / 2],
		bottom: [x + width / 2, y + height - 2],
		left: [x + 2, y + height / 2]
	};
	const covered = Object.entries(points)
		.filter(([, [atX, atY]]) => !card().contains(document.elementFromPoint(atX, atY)))
		.map(([edge]) => edge);
	const window_ = { width: innerWidth, height: innerHeight };

	const closeButton = [...card().querySelectorAll('button')].find(
		(button) => button.textContent.trim() === 'Close'
	);
	if (!closeButton) throw new Error('The card has no Close button.');
	// Focus starts in the card, so its return to the row is a move.
	closeButton.focus();
	click(closeButton);
	const afterButton = await focusBackOnRow();

	await open();
	const inCard = [...card().querySelectorAll('button')].find(
		(button) => button.textContent.trim() === 'Close'
	);
	inCard.focus();
	inCard.dispatchEvent(
		new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true })
	);
	const afterEscape = await focusBackOnRow();

	return {
		closedToolbar,
		openToolbar,
		card: cardBox,
		window: window_,
		covered,
		focus: { 'the Close button': afterButton, Escape: afterEscape },
		errors
	};
}

const moved = (from, to) =>
	!from || !to || ['x', 'y', 'width', 'height'].some((side) => Math.abs(from[side] - to[side]) > 1);

/** What is wrong with one launch's readings, if anything. */
function faults({ closedToolbar, openToolbar, card, window, covered, focus }) {
	const found = [];
	const names = new Set([...Object.keys(closedToolbar), ...Object.keys(openToolbar)]);
	if (!names.size) found.push('no toolbar control was read');
	const shifted = [...names].filter((name) => moved(closedToolbar[name], openToolbar[name]));
	if (shifted.length) found.push(`moved when the record opened: ${shifted.join(', ')}`);
	if (
		card.x < 0 ||
		card.y < 0 ||
		card.x + card.width > window.width ||
		card.y + card.height > window.height
	) {
		found.push(`the card is not wholly inside the window: ${JSON.stringify(card)}`);
	}
	if (covered.length) found.push(`something else is drawn over the card's ${covered.join(', ')}`);
	for (const [way, { onRow, focused }] of Object.entries(focus)) {
		if (!onRow) found.push(`focus did not return to the row after ${way}, it is on ${focused}`);
	}
	return found;
}

export async function run(app) {
	const seeded = app.database('seed');
	await app.launch({ database: seeded, config: { passphrase: PASSPHRASE, step: 'seed' } });

	const records = [];
	const layout = {};
	const failed = [];
	for (const motion of MOTION) {
		process.stderr.write(`record-panel: Reduce motion ${motion}\n`);
		const { errors, ...readings } = await app.launch({
			database: app.copyDatabase(seeded, motion),
			config: { passphrase: PASSPHRASE, step: 'measure', motion, opened: OPENED }
		});
		for (const when of ['closedToolbar', 'openToolbar']) {
			for (const [name, box] of Object.entries(readings[when])) {
				layout[`${motion} ${when} ${name}`] = box;
			}
		}
		layout[`${motion} card`] = readings.card;
		// Times ten, so one error more or fewer is over the 1 px that `--compare` allows.
		layout[`${motion} console errors`] = { x: errors.length * 10, y: 0, width: 0, height: 0 };
		records.push({
			motion,
			toolbarControls: Object.keys(readings.closedToolbar).length,
			card: readings.card,
			window: readings.window,
			covered: readings.covered,
			focus: readings.focus,
			consoleErrors: errors
		});
		failed.push(...faults(readings).map((fault) => `Reduce motion ${motion}: ${fault}`));
	}
	if (failed.length) throw new Error(`${failed.join('. ')}.`);
	return { records, layout };
}
