/**
 *   npm run check:app -- bullseye [--save <file>] [--compare <file>]
 *
 * Save the chart boxes on the base commit, then compare on the same Mac. The
 * backdrop takes focus only in Committee view. The fitted chart takes it in
 * Overview itself and has no Committee view.
 */
const PASSPHRASE = 'synthetic check passphrase';

/** Runs in the web view, so it can use nothing from outside its own body. */
export async function page(check, config) {
	const { api, click, firstFrame, frame, requireVisible, waitFor } = check;
	const { passphrase, motion } = config;
	const boot = await api('GET', '/api/boot-status');

	async function seed() {
		await api('POST', '/api/boot-create', { passphrase, confirm: passphrase });
		const { worksite } = await api('POST', '/api/worksite', {});
		await api('PUT', '/api/attributes', [], worksite.id);
		// One Worker per ring, in the chart's inside-out focus order.
		const ids = [];
		for (const assessment of ['Leader', 'Activist', 'Supporter']) {
			const { worker } = await api(
				'POST',
				'/api/workers',
				{
					name: `Synthetic Worker ${ids.length + 1}`,
					email: '',
					phone: '',
					assessment,
					attributes: {},
					agitations: [],
					languages: [],
					relationships: [],
					notes: []
				},
				worksite.id
			);
			ids.push(worker.id);
		}
		return { ids };
	}

	if (boot.state === 'locked') {
		if (config.step === 'seed') return seed();
		await api('POST', '/api/boot-unlock', { passphrase });
		await api('PUT', '/api/settings', { reduceMotion: motion });
		location.assign('/overview');
		return undefined;
	}

	const find = (selector) => document.querySelector(selector);
	const full = motion === 'full';
	const container = full ? '[data-bullseye-layer]' : '.no-scroll-chart';
	const chart = await waitFor(
		`the ${motion} Bullseye after the reveal`,
		() =>
			document.documentElement.dataset.motion === motion &&
			!find('#splash') &&
			find('[data-dashboard-root][data-entrance-animation-state="complete"]') &&
			find(`${container} svg[role="group"]`)
	);
	await document.fonts.ready;
	await frame();

	function box() {
		requireVisible();
		const { x, y, width, height } = chart.getBoundingClientRect();
		if (!width || !height) throw new Error(`Empty chart box with Reduce motion ${motion}.`);
		return { x, y, width, height };
	}

	async function switchView(focused) {
		const control = focused ? '[data-focus-toggle]' : '[data-focus-back]';
		click(await waitFor(control, () => find(`${control}:not([inert] *)`)));
		await firstFrame(
			focused ? 'Committee view' : 'Overview',
			() =>
				find(`[data-dashboard-root][data-focused="${focused}"]`) &&
				['[data-dashboard]', '[data-committee-column]', '.focus-scale'].every(
					(selector) => find(selector)?.getAnimations().length === 0
				)
		);
	}

	const layout = { [`${motion} after reveal`]: box() };
	if (full) {
		await switchView(true);
	} else if (find('[data-focus-toggle], [data-focus-back]')) {
		throw new Error('Committee view was offered with reduced motion.');
	}

	const dots = [...chart.querySelectorAll('circle[data-worker-id]')];
	if (
		dots.length !== config.ids.length ||
		dots.some((dot, i) => dot.dataset.workerId !== config.ids[i])
	) {
		throw new Error(`Unexpected dot order with Reduce motion ${motion}.`);
	}
	const focus = [];
	async function expectFocus(key, index) {
		await frame();
		const active = dots.indexOf(document.activeElement);
		if (active !== index || dots.some((dot, i) => dot.tabIndex !== (i === index ? 0 : -1))) {
			throw new Error(
				`${motion} ${key}: expected focus and the tab stop on dot ${index}, focused ${active}.`
			);
		}
		focus.push(active);
	}

	dots.find((dot) => dot.tabIndex === 0)?.focus();
	await expectFocus('start', 0);
	for (const [key, index] of [
		['ArrowRight', 1],
		['ArrowDown', 2],
		['ArrowLeft', 1],
		['ArrowUp', 0]
	]) {
		document.activeElement.dispatchEvent(
			new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true })
		);
		await expectFocus(key, index);
	}
	if (full) {
		await switchView(false);
		layout['full after Committee'] = box();
	}
	return { layout, focus };
}

export async function run(app) {
	const seeded = app.database('seed');
	const { ids } = await app.launch({
		database: seeded,
		config: { passphrase: PASSPHRASE, step: 'seed' }
	});
	const layout = {};
	const focus = {};
	for (const motion of ['full', 'reduce']) {
		process.stderr.write(`bullseye: Reduce motion ${motion}\n`);
		const result = await app.launch({
			database: app.copyDatabase(seeded, motion),
			config: { passphrase: PASSPHRASE, step: 'measure', motion, ids }
		});
		Object.assign(layout, result.layout);
		focus[motion] = result.focus;
	}
	return { layout, focus };
}
