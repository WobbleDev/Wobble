import { test, expect } from './fixtures.ts';
import { openWorkersTable, seedInspectorWorkers } from './workers-table-page.ts';

// Temporary diagnostic, removed before review.
test('probe static', async ({ page }) => {
	for (const mode of ['plain', 'focusOnly', 'focusSelect', 'focusSelectNextFrame', 'emptySelect']) {
		await page.setContent(
			`<div id=s style="width:600px;height:200px;overflow:auto"><div style="position:relative;height:100px"><div style="position:absolute;right:0;width:320px;transform:translateX(100%)"><input id=i value="abc" style="width:200px"></div></div></div>`
		);
		const seen = await page.evaluate(async (mode) => {
			const s = document.getElementById('s')!;
			const i = document.getElementById('i') as HTMLInputElement;
			const frame = () => new Promise((r) => requestAnimationFrame(r));
			if (mode === 'emptySelect') i.value = '';
			i.focus(mode === 'plain' ? undefined : { preventScroll: true });
			const out = [s.scrollLeft];
			if (mode === 'focusSelectNextFrame') await frame();
			if (mode !== 'plain' && mode !== 'focusOnly') i.select();
			out.push(s.scrollLeft);
			for (let k = 0; k < 4; k++) {
				await frame();
				out.push(s.scrollLeft);
			}
			return out;
		}, mode);
		console.log('STATIC', mode, seen.join(' '));
	}
});

test('probe app', async ({ page, request }) => {
	await openWorkersTable(page, request, { seed: seedInspectorWorkers });
	await page.evaluate(() => {
		const s = document.querySelector('[data-testid="tab-scroll-viewport"]') as HTMLElement;
		const log: string[] = [];
		(window as unknown as { __log: string[] }).__log = log;
		const start = performance.now();
		const note = (what: string, el?: Element) =>
			log.push(
				`${Math.round(performance.now() - start)} ${what} left=${s.scrollLeft} width=${s.scrollWidth - s.clientWidth} x=${el ? Math.round(el.getBoundingClientRect().x) : '-'}`
			);
		for (const name of ['focus', 'select'] as const) {
			const original = HTMLInputElement.prototype[name] as (...args: unknown[]) => void;
			HTMLInputElement.prototype[name] = function (this: HTMLInputElement, ...args: unknown[]) {
				note(`${name} ${JSON.stringify(args)} before`, this);
				original.apply(this, args);
				note(`${name} after`, this);
			};
		}
		s.addEventListener('scroll', () => note('SCROLL', document.activeElement ?? undefined));
		let frames = 0;
		const tick = () => {
			note('frame', document.activeElement ?? undefined);
			if (++frames < 12) requestAnimationFrame(tick);
		};
		requestAnimationFrame(tick);
	});
	await page.getByRole('button', { name: 'New Worker', exact: true }).click();
	await page.waitForTimeout(700);
	const log = await page.evaluate(() => (window as unknown as { __log: string[] }).__log);
	if (log.some((line) => !line.includes('left=0'))) console.log('BAD\n' + log.join('\n'));
	else console.log('ok');
	await expect(page.getByTestId('record-panel')).toBeVisible();
});
