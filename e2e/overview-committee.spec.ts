import { randomUUID } from 'node:crypto';
import type { APIRequestContext, Page } from '@playwright/test';
import { wireDefinitions } from './answer-wire.ts';
import { createWorker } from './api.ts';
import { expect, test } from './fixtures.ts';
import { appReady } from './page-ready.ts';
import { holdRootAppearance } from './appearance.ts';
import { call } from './calls.ts';

/**
 * My Committee: focusing the bullseye brings in a column of the Leaders beside the chart.
 * Its rows pin the same Worker the chart's dots do.
 */

async function seedCommittee(request: APIRequestContext) {
	const deptId = randomUUID();
	const configured = await call(
		request,
		'saveAttributes',
		wireDefinitions([
			{
				id: deptId,
				name: 'Department',
				kind: 'category',
				options: ['Front of House', 'Back of House', 'Kitchen']
			}
		])
	);
	expect(configured.ok()).toBeTruthy();
	const crew: [string, string, string][] = [
		['Zara', 'Leader', 'Back of House'],
		['Ana', 'Leader', 'Front of House'],
		['Beto', 'Supporter', 'Front of House'],
		['Carla', 'Activist', 'Front of House'],
		['Diego', 'Disengaged', 'Back of House'],
		['Elena', 'Hostile', 'Back of House'],
		['Felipe', 'Supporter', 'Back of House'],
		['Gloria', 'Unassessed', 'Back of House'],
		['Hugo', 'Supporter', 'Back of House'],
		['Ines', 'Supporter', 'Front of House'],
		['Joel', 'Supporter', 'Kitchen']
	];
	// The Leaders come last, so their ties can name the Workers made before them: Ana knows
	// Beto, Carla and Diego; Zara knows only Beto.
	const ids = new Map<string, string>();
	for (const [name, assessment, dept] of crew.filter(([, kind]) => kind !== 'Leader')) {
		ids.set(
			name,
			await createWorker(request, { name, assessment, attributes: { [deptId]: dept } })
		);
	}
	const ties: Record<string, string[]> = { Ana: ['Beto', 'Carla', 'Diego'], Zara: ['Beto'] };
	for (const [name, assessment, dept] of crew.filter(([, kind]) => kind === 'Leader')) {
		await createWorker(request, {
			name,
			assessment,
			attributes: { [deptId]: dept },
			relationships: ties[name].map((tied) => ids.get(tied)!)
		});
	}
}

const edge = (page: Page) =>
	page.locator('[data-focus-toggle]:not([inert] *), [data-focus-back]:not([inert] *)');
const column = (page: Page) => page.locator('[data-committee-column]');
const members = (page: Page) => page.locator('[data-committee-member]');

test('a crowded committee draws every tie before hover or focus', async ({ page, request }) => {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	const activists: string[] = [];
	for (let i = 0; i < 8; i++) {
		activists.push(await createWorker(request, { name: 'Activist ' + i, assessment: 'Activist' }));
	}
	for (let i = 0; i < 8; i++) {
		await createWorker(request, {
			name: 'Leader ' + i,
			assessment: 'Leader',
			relationships: activists
		});
	}
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);
	await edge(page).click();
	await expect(column(page)).toHaveCSS('opacity', '1');
	const ties = page.locator('path.tie');
	await expect(ties).toHaveCount(64);
	const visibleRoutes = () =>
		ties.evaluateAll((paths) => {
			const drawn = paths.filter((path) => {
				const style = getComputedStyle(path);
				return (
					style.visibility === 'visible' &&
					Number(style.opacity) > 0 &&
					style.stroke !== 'none' &&
					path.getClientRects().length > 0
				);
			});
			return new Set(drawn.map((path) => path.getAttribute('d'))).size;
		});
	await expect.poll(visibleRoutes).toBe(64);
	await members(page).first().click();
	await expect(page.locator('path.tie:not(.dimmed)')).toHaveCount(8);
	await expect.poll(visibleRoutes).toBe(64);
});

test('lists the Leaders beside the focused bullseye, and hides at rest', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);

	// At rest the column is out of the page: inert, and out of the reading order.
	await expect(column(page)).toHaveAttribute('inert', '');
	await expect(column(page)).toHaveCSS('opacity', '0');

	await edge(page).click();
	await expect(column(page)).not.toHaveAttribute('inert', '');
	await expect(column(page)).toHaveCSS('opacity', '1');
	await expect(column(page).getByRole('heading', { name: 'My Committee' })).toBeVisible();

	// Two Leaders, by name, under the Departments the dashboard groups by; the Department
	// with Workers and no Leader still stands there, saying so.
	await expect(members(page)).toHaveCount(2);
	await expect(members(page).first()).toContainText('Ana');
	await expect(members(page).last()).toContainText('Zara');
	const sections = column(page).locator('[data-committee-section]');
	await expect(sections).toHaveCount(3);
	await expect(sections.nth(0).getByRole('heading')).toContainText('Front of House');
	await expect(sections.nth(0).getByRole('heading')).toContainText('1 / 1');
	await expect(sections.nth(1)).toContainText('Zara');
	await expect(sections.nth(2).getByRole('heading')).toContainText('Kitchen');
	await expect(sections.nth(2).locator('[data-committee-gap]')).toHaveText('No Leader yet');

	// Each row says how many Workers it knows, in words for a screen reader.
	await expect(members(page).first().locator('[data-committee-ties]')).toHaveText(/3 ties/);
	await expect(members(page).last().locator('[data-committee-ties]')).toHaveText(/1 tie/);

	// Eleven Workers at 1 Leader per 5 need three Leaders: one is still missing.
	await expect(column(page).locator('[data-committee-coverage]')).toContainText('2 / 3 Leaders');
	await expect(column(page).locator('[data-committee-short]')).toHaveText('1 more needed');
});

test('a row pins that Leader on the chart, and a second press clears it', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);
	await edge(page).click();

	const row = members(page).first();
	await expect(column(page).locator('[data-committee-detail]')).toHaveCount(0);
	await row.click();
	await expect(row).toHaveAttribute('aria-pressed', 'true');
	// The pinned Leader opens: how far their ties reach, and who they are, nearest ring first.
	const detail = column(page).locator('[data-committee-detail]');
	await expect(detail).toContainText('Out to Disengaged');
	await expect(detail).toContainText('Carla, Beto, Diego');
	const id = (await row.getAttribute('data-committee-member'))!;
	await expect(page.locator('circle[data-worker-id][data-selected]')).toHaveAttribute(
		'data-worker-id',
		id
	);

	await row.click();
	await expect(row).toHaveAttribute('aria-pressed', 'false');
	await expect(page.locator('circle[data-worker-id][data-selected]')).toHaveCount(0);

	// Returning to the dashboard drops a pin.
	await row.click();
	await expect(row).toHaveAttribute('aria-pressed', 'true');
	await page.keyboard.press('Escape');
	await edge(page).click();
	await expect(row).toHaveAttribute('aria-pressed', 'false');
});

test('a long list fades at its foot until it is scrolled to the end', async ({ page, request }) => {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	for (const name of [
		'Ana',
		'Nico',
		'Olga',
		'Pablo',
		'Quinn',
		'Rosa',
		'Sam',
		'Tess',
		'Uma',
		'Vera',
		'Wes',
		'Xena'
	]) {
		await createWorker(request, { name, assessment: 'Leader' });
	}
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/overview');
	await appReady(page);
	await edge(page).click();

	const region = column(page).locator('[data-scroll-region]');
	await expect(region).toHaveCSS('mask-image', /linear-gradient/);
	await region.evaluate((node) => node.scrollTo({ top: node.scrollHeight }));
	await expect(region).toHaveCSS('mask-image', 'none');
});

test('coverage marks stay inside their card at the narrow floor', async ({ page, request }) => {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	// Sixty Workers need twelve Leaders: more marks than the narrow card's row can hold.
	for (let index = 0; index < 60; index++) {
		await createWorker(request, {
			name: `Worker ${index}`,
			assessment: index < 8 ? 'Leader' : 'Supporter'
		});
	}
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/overview');
	await appReady(page);

	const outside = await page.evaluate(
		() =>
			[...document.querySelectorAll('[data-dashboard] [data-coverage-marks]')].filter((marks) => {
				const card = marks.closest('section')!.getBoundingClientRect();
				const box = marks.getBoundingClientRect();
				return box.right > card.right - 1 || box.bottom > card.bottom + 1;
			}).length
	);
	expect(outside).toBe(0);
});

test('locks the Committee card and both header lines as the Committee grows', async ({
	page,
	request
}) => {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	// One Worker per Leader, so every Leader is also needed and the last reading is the
	// widest the card holds: 120 / 120 Leaders.
	expect((await call(request, 'changeWorksite', { committeeGoal: 1 })).ok()).toBeTruthy();
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/overview');
	await appReady(page);

	const sizes = [3, 12, 28, 120];
	const readings: {
		width: number;
		height: number;
		row1Height: number;
		headingHeight: number;
		headingLine: number;
		headingOffset: number;
		figureHeight: number;
		unitsHeight: number;
		unitsLine: number;
		figureOffset: number;
		headingClipped: boolean;
		figureClipped: boolean;
		figureOverflow: number;
		figureLines: number;
		figureText: string;
		figureHasCheck: boolean;
		caption: string | null;
	}[] = [];
	let created = 0;
	for (const size of sizes) {
		for (; created < size; created += 1) {
			await createWorker(request, { name: `Leader ${created}`, assessment: 'Leader' });
		}
		await page.reload();
		await appReady(page);
		readings.push(
			await page.evaluate(() => {
				const card = document.querySelector('[data-coverage-card]') as HTMLElement;
				const dashboard = document.querySelector('[data-dashboard]') as HTMLElement;
				const cardBox = card.getBoundingClientRect();
				const heading = card.querySelector('h2') as HTMLElement;
				const figure = card.querySelector('[data-coverage-figure]') as HTMLElement;
				const units = card.querySelector('[data-coverage-units]') as HTMLElement;
				const sections = [...dashboard.querySelectorAll(':scope > section')] as HTMLElement[];
				const top = Math.min(...sections.map((section) => section.getBoundingClientRect().top));
				const row1 = sections.filter(
					(section) => Math.abs(section.getBoundingClientRect().top - top) < 1
				);
				const row1Height =
					Math.max(...row1.map((section) => section.getBoundingClientRect().bottom)) - top;
				const range = document.createRange();
				range.selectNodeContents(units);
				return {
					width: cardBox.width,
					height: cardBox.height,
					row1Height,
					headingHeight: heading.getBoundingClientRect().height,
					headingLine: parseFloat(getComputedStyle(heading).lineHeight),
					headingOffset: heading.getBoundingClientRect().top - cardBox.top,
					figureHeight: figure.getBoundingClientRect().height,
					unitsHeight: units.getBoundingClientRect().height,
					unitsLine: parseFloat(getComputedStyle(units).lineHeight),
					figureOffset: figure.getBoundingClientRect().top - cardBox.top,
					headingClipped: heading.scrollWidth > heading.clientWidth + 1,
					figureClipped: units.scrollWidth > units.clientWidth + 1,
					figureOverflow: units.scrollWidth - units.clientWidth,
					figureLines: new Set([...range.getClientRects()].map((line) => Math.round(line.top)))
						.size,
					figureText: units.textContent?.trim() ?? '',
					figureHasCheck: Boolean(figure.querySelector('svg')),
					caption: card.textContent?.match(/= \d+ Leaders/)?.[0] ?? null
				};
			})
		);
	}

	const baseline = readings[0];
	for (const reading of readings) {
		expect(reading.width).toBeCloseTo(baseline.width, 0);
		expect(reading.height).toBeCloseTo(baseline.height, 0);
		expect(reading.row1Height).toBeCloseTo(baseline.row1Height, 0);
		expect(reading.headingHeight).toBeCloseTo(reading.headingLine, 0);
		expect(reading.figureHeight).toBeCloseTo(baseline.figureHeight, 0);
		expect(reading.unitsHeight).toBeCloseTo(reading.unitsLine, 0);
		expect(reading.headingOffset).toBeCloseTo(baseline.headingOffset, 0);
		expect(reading.figureOffset).toBeCloseTo(baseline.figureOffset, 0);
		expect(reading.headingClipped).toBe(false);
		expect(reading.figureClipped).toBe(false);
	}
	expect(readings[3].caption).toMatch(/= \d+ Leaders/);

	// 120 / 120 Leaders is the longest reading the card must hold whole: it keeps to one
	// line, without an ellipsis, with the target-met check beside it.
	const long = readings[3];
	expect(long.figureText).toBe('120 / 120 Leaders');
	expect(long.figureClipped).toBe(false);
	expect(long.figureOverflow).toBeLessThanOrEqual(1);
	expect(long.figureLines).toBe(1);
	expect(long.figureHasCheck).toBe(true);
});

test('the coverage card carries the way in, flies in as the column head, and the page title follows', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);

	// The toggle stands on the Committee coverage card, and nowhere else at rest.
	await expect(page.locator('[data-coverage-card] [data-focus-toggle]')).toBeVisible();
	await expect(page.locator('[data-focus-toggle]')).toHaveCount(1);
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('Overview');

	// The card's figure and marks keep their size in the column head, so the type does not
	// change under the reader's eye while the card becomes the head.
	const look = () =>
		page.evaluate(() => {
			const size = (selector: string, within: string) => {
				const el = document.querySelector(`${within} ${selector}`);
				return el ? getComputedStyle(el).fontSize + '/' + el.getBoundingClientRect().width : null;
			};
			return {
				card: [
					size('[data-coverage-units]', '[data-coverage-card]'),
					size('[data-mark]', '[data-coverage-card]')
				],
				head: [
					size('span', '[data-committee-coverage]'),
					size('[data-mark]', '[data-committee-column]')
				]
			};
		});
	const origin = (await page.locator('[data-dashboard] > section').first().boundingBox())!;
	const before = await look();
	expect(before.card[0]!.split('/')[0]).toBe(before.head[0]!.split('/')[0]);
	expect(before.card[1]).toBe(before.head[1]);

	await page.locator('[data-focus-toggle]').click();
	// Check the visible handoff, independent of how the browser animates it.
	await expect(column(page).locator('li').first()).toHaveCSS('opacity', '1');
	await expect(column(page)).toHaveCSS('opacity', '1');

	// The column should land flush with the same left and top edges as Overall support.
	await expect
		.poll(async () => {
			const box = (await column(page).boundingBox())!;
			return Math.max(Math.abs(box.x - origin.x), Math.abs(box.y - origin.y));
		})
		.toBeLessThanOrEqual(1);

	// The page names where it is, and the trail's Overview crumb is a way back.
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('My Committee');
	await expect(page.locator('[data-focus-back]')).toBeVisible();
	// Every crumb speaks in the same voice: the Overview crumb is a button, and still reads in
	// the trail's upper-case mono like its neighbours.
	const voice = (selector: string) =>
		page.locator(selector).evaluate((el) => {
			const style = getComputedStyle(el);
			return [style.textTransform, style.fontFamily, style.fontSize, style.letterSpacing];
		});
	expect(await voice('[data-breadcrumb-back]')).toEqual(
		await voice('[data-slot="breadcrumb-page"]')
	);
	await expect(page.locator('[data-breadcrumb-back]')).toHaveCSS('text-transform', 'uppercase');
	await page.locator('[data-breadcrumb-back]').click();
	await expect(page.getByRole('heading', { level: 1 })).toHaveText('Overview');
	await expect(page.locator('[data-dashboard-root]')).toHaveAttribute('data-focused', 'false');
	await expect(page.locator('[data-coverage-card] [data-focus-toggle]')).toBeVisible();

	// The head's own button leaves too.
	await page.locator('[data-focus-toggle]').click();
	await page.locator('[data-focus-back]').click();
	await expect(page.locator('[data-dashboard-root]')).toHaveAttribute('data-focused', 'false');
});

test('the coverage card does not fly when motion is reduced, and the column still arrives', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);
	// The Reduce motion setting writes this attribute on the root; set here, after the chart
	// backdrop is up, so the focus still runs and only the flight's own guard is under test.
	await holdRootAppearance(page, { motion: 'reduce' });

	await page.locator('[data-focus-toggle]').click();
	await expect(column(page)).not.toHaveAttribute('inert', '');
	// No script animation: the column's plain fade is all that runs, and it collapses to 1ms.
	const flights = await column(page).evaluate(
		(el) => el.getAnimations().filter((animation) => !(animation instanceof CSSTransition)).length
	);
	expect(flights).toBe(0);
	await expect(column(page)).toHaveCSS('opacity', '1');
	await expect(column(page)).toHaveCSS('transform', 'none');
	await expect(column(page).locator('[data-committee-rows]')).toHaveCSS('opacity', '1');

	// And back: the column goes without a flight too.
	await page.locator('[data-focus-back]').click();
	await expect(column(page)).toHaveCSS('opacity', '0');
	await expect(column(page)).toHaveCSS('transform', 'none');
});

test('the scroll viewport does not clip the cards: no overflow clip over their blur', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);
	// An `overflow: clip` on the viewport cut the cards' 1px right border where it met their
	// backdrop blur in WebKit; the no-scroll surface's own `hidden` leaves the border whole.
	const viewport = page.locator('[data-scroll-viewport]');
	await expect(viewport).not.toHaveCSS('overflow-y', 'clip');
	await expect(viewport).not.toHaveCSS('overflow-x', 'visible');
	// And the cards still end a gutter inside it, so nothing of them is outside to clip.
	const edge = await page.evaluate(() => {
		const root = document.querySelector('[data-dashboard-root]')!.getBoundingClientRect();
		return [...document.querySelectorAll('[data-dashboard] .panel')].map(
			(panel) => root.right - panel.getBoundingClientRect().right
		);
	});
	for (const gap of edge) expect(gap).toBeGreaterThanOrEqual(1);
});

test('flips colliding pinned tie name tags clear of one another', async ({ page, request }) => {
	expect((await call(request, 'saveAttributes', wireDefinitions([]))).ok()).toBeTruthy();
	const leaderId = await createWorker(request, { name: 'Ada', assessment: 'Leader' });
	for (const name of ['Bea', 'Cal', 'Dot', 'Eve', 'Fay']) {
		await createWorker(request, { name, assessment: 'Activist', relationships: [leaderId] });
	}

	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);
	await edge(page).click();
	await members(page).first().click();

	const tags = page.locator('[data-dot-name]');
	await expect(tags).toHaveCount(6);
	// Dot positions follow the Workers' generated ids, so whether any two tags collide
	// above their dots differs from run to run. What must always hold, once the tags are
	// measured, is that none covers another and the Leader keeps the place above.
	// (Which way a colliding tie moves is covered by tag-placement.spec.ts.)
	const readBoxes = () =>
		tags.evaluateAll((nodes) =>
			nodes.map((node) => {
				const box = node.getBoundingClientRect();
				return {
					id: node.getAttribute('data-dot-name') as string,
					side: node.getAttribute('data-tag-side'),
					left: box.left,
					top: box.top,
					right: box.right,
					bottom: box.bottom
				};
			})
		);
	type Box = Awaited<ReturnType<typeof readBoxes>>[number];
	const overlapping = (boxes: Box[]) => {
		const pairs: string[] = [];
		for (let first = 0; first < boxes.length; first += 1) {
			for (let second = first + 1; second < boxes.length; second += 1) {
				const a = boxes[first];
				const b = boxes[second];
				if (
					Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0 &&
					Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0
				)
					pairs.push(`${a.id}/${b.id}`);
			}
		}
		return pairs;
	};

	// The first frame leaves every tag above; the placement settles once each is measured.
	await expect.poll(async () => overlapping(await readBoxes())).toEqual([]);
	const boxes = await readBoxes();
	// The selected Leader keeps the preferred place above its dot.
	expect(boxes.find((box) => box.id === leaderId)?.side).toBe('above');
});

test('the Committee column takes glass, the label floor and a 2px focus outline', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1440, height: 874 });
	await page.goto('/overview');
	await appReady(page);

	const columnBox = column(page);
	await expect(columnBox).toHaveAttribute('data-material', 'glass');
	await expect(columnBox).toHaveCSS('border-radius', '0px');

	await edge(page).focus();
	await page.keyboard.press('Enter');
	await expect(page.locator('[data-focus-back]')).toBeFocused();

	const headingSize = await columnBox
		.locator('[data-committee-section] h3')
		.first()
		.evaluate((element) => parseFloat(getComputedStyle(element).fontSize));
	expect(headingSize).toBeGreaterThanOrEqual(11);

	const outline = await page.locator('[data-focus-back]').evaluate((element) => {
		const style = getComputedStyle(element);
		return { style: style.outlineStyle, width: style.outlineWidth, offset: style.outlineOffset };
	});
	expect(outline).toEqual({ style: 'solid', width: '2px', offset: '2px' });

	// The vendored table head is the Map table's and the CSV review's; both take
	// the same 11px Label floor as the rest of the label role.
	await page.goto('/mapping');
	await appReady(page);
	const header = page.locator('th[data-slot="table-head"]').first();
	await expect(header).toBeAttached();
	const headerSize = await header.evaluate((element) =>
		parseFloat(getComputedStyle(element).fontSize)
	);
	expect(headerSize).toBeGreaterThanOrEqual(11);
});

test('keeps Overall support and Committee cards below the tab scroller top at the floor', async ({
	page,
	request
}) => {
	await seedCommittee(request);
	await page.setViewportSize({ width: 1024, height: 640 });
	await page.goto('/overview');
	await appReady(page);

	const viewport = page.getByTestId('tab-scroll-viewport');
	const viewportBox = await viewport.boundingBox();
	expect(viewportBox).not.toBeNull();

	for (const name of ['Overall support', 'Committee']) {
		const card = page.getByRole('region', { name });
		await expect(card).toBeVisible();
		const cardBox = await card.boundingBox();
		expect(cardBox).not.toBeNull();
		expect(
			cardBox!.y,
			`${name} card top must not sit above the tab scroller`
		).toBeGreaterThanOrEqual(viewportBox!.y);
	}
});
