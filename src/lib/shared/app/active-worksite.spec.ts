import { describe, expect, it, vi } from 'vitest';
import type { WorksiteDataset } from './worksite-dataset.ts';
import { createActiveWorksite } from './active-worksite.ts';

function snapshot(id: string | null, name = ''): WorksiteDataset {
	return { worksite: id ? { id, name } : null, workers: [], name } as unknown as WorksiteDataset;
}
const flush = () => new Promise((done) => setTimeout(done, 0));

function setup(first: string | null = 'a') {
	let stored = first;
	const reads: {
		id: string | null;
		resolve: (s: WorksiteDataset) => void;
		reject: (e: Error) => void;
	}[] = [];
	let page: WorksiteDataset | undefined;
	let dropped = 0;
	let holding = false;
	const held: (() => void)[] = [];
	const host = {
		remembered: () => stored,
		remember: vi.fn((id: string | null) => void (stored = id)),
		choose: vi.fn(async () => {}),
		read: vi.fn(
			(id: string | null) =>
				new Promise<WorksiteDataset>((resolve, reject) => reads.push({ id, resolve, reject }))
		),
		show: vi.fn<(href?: string) => Promise<void>>(async () => {
			if (holding) await new Promise<void>((done) => held.push(done));
			const next = await owner.load();
			if (dropped > 0) dropped -= 1;
			else page = next;
		}),
		isShown: (s: WorksiteDataset) => page === s
	};
	const owner = createActiveWorksite(host);
	return {
		owner,
		host,
		reads,
		page: () => page,
		stored: () => stored,
		store: (id: string) => (stored = id),
		showOlder: (s: WorksiteDataset) => (page = s),
		drop: (n: number) => (dropped = n),
		/** Makes every reload from now on wait until the test lets it run. */
		hold: () => (holding = true),
		held,
		/** Runs the held reloads, oldest first, then answers reads and reloads until none is left. */
		async settle() {
			let answeredReads = 1;
			do {
				for (const run of held.splice(0)) run();
				await flush();
				for (const read of reads.slice(answeredReads)) read.resolve(snapshot(read.id, 'later'));
				answeredReads = reads.length;
				await flush();
			} while (held.length > 0 || reads.length > answeredReads);
		}
	};
}

describe('the Active Worksite', () => {
	it('shares one following read between refreshes asked for during a read', async () => {
		const t = setup();
		const one = t.owner.refresh();
		await flush();
		const during = [t.owner.refresh(), t.owner.refresh(), t.owner.refresh()];
		expect(t.reads).toHaveLength(1);
		t.reads[0].resolve(snapshot('a', '1'));
		await one;
		await flush();
		expect(t.reads).toHaveLength(2);
		const last = snapshot('a', '2');
		t.reads[1].resolve(last);
		await Promise.all(during);
		expect(t.page()).toBe(last);
		expect(t.reads).toHaveLength(2);
	});

	it('ignores a reply for the old Worksite after a switch, and does not remember it', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		const open = t.owner.open('b', { goto: '/overview' });
		await flush();
		t.reads[0].resolve(snapshot('a'));
		await flush();
		expect(t.reads[1].id).toBe('b');
		expect(t.stored()).toBe('a');
		expect(t.page()).toBeUndefined();
		const b = snapshot('b');
		t.reads[1].resolve(b);
		await Promise.all([refresh, open]);
		expect(t.stored()).toBe('b');
		expect(t.page()).toBe(b);
		expect(t.host.show).toHaveBeenCalledWith('/overview');
	});

	it('shows the last choice after switching away and back', async () => {
		const t = setup();
		const b = t.owner.open('b');
		await flush();
		const a = t.owner.open('a');
		await flush();
		t.reads[0].resolve(snapshot('b'));
		await flush();
		expect(t.reads[1].id).toBe('a');
		const back = snapshot('a');
		t.reads[1].resolve(back);
		await Promise.all([a, b]);
		expect(t.stored()).toBe('a');
		expect(t.page()).toBe(back);
	});

	it('changes nothing when the other Worksite is refused or cannot be read', async () => {
		const t = setup();
		t.host.choose.mockRejectedValueOnce(new Error('gone'));
		await expect(t.owner.open('b')).rejects.toThrow('gone');
		expect(t.reads).toHaveLength(0);
		const open = t.owner.open('b');
		await flush();
		t.reads[0].reject(new Error('unreadable'));
		await expect(open).rejects.toThrow('unreadable');
		expect(t.host.show).not.toHaveBeenCalled();
		expect(t.stored()).toBe('a');
		void t.owner.refresh();
		await flush();
		expect(t.reads[1].id).toBe('a');
	});

	it('keeps the last good data when a read fails, and a later request reads again', async () => {
		const t = setup();
		const first = t.owner.refresh();
		await flush();
		const good = snapshot('a');
		t.reads[0].resolve(good);
		await first;
		const failing = t.owner.refresh();
		await flush();
		const waiting = t.owner.refresh();
		t.reads[1].reject(new Error('offline'));
		await expect(failing).rejects.toThrow('offline');
		expect(t.page()).toBe(good);
		await flush();
		const next = snapshot('a');
		t.reads[2].resolve(next);
		await waiting;
		expect(t.page()).toBe(next);
	});

	it('remembers the Worksite the core fell back to, or none', async () => {
		const t = setup('deleted');
		const one = t.owner.refresh();
		await flush();
		t.reads[0].resolve(snapshot('b'));
		await one;
		expect(t.stored()).toBe('b');
		const two = t.owner.refresh();
		await flush();
		t.reads[1].resolve(snapshot(null));
		await two;
		expect(t.stored()).toBeNull();
	});

	it('discards a reply when other code changed the remembered Worksite meanwhile', async () => {
		const t = setup();
		const load = t.owner.load();
		await flush();
		t.store('b');
		t.reads[0].resolve(snapshot('a'));
		await flush();
		expect(t.reads[1].id).toBe('b');
		const b = snapshot('b');
		t.reads[1].resolve(b);
		await expect(load).resolves.toBe(b);
		expect(t.stored()).toBe('b');
	});

	it('shows the data again when a navigation was cancelled or loaded older data', async () => {
		const t = setup();
		t.drop(1);
		const refresh = t.owner.refresh();
		await flush();
		const data = snapshot('a');
		t.reads[0].resolve(data);
		await refresh;
		expect(t.host.show).toHaveBeenCalledTimes(2);
		expect(t.page()).toBe(data);

		await t.owner.afterNavigation();
		expect(t.host.show).toHaveBeenCalledTimes(2);
		t.showOlder(snapshot('a'));
		await t.owner.afterNavigation();
		expect(t.page()).toBe(data);
		expect(t.reads).toHaveLength(1);
	});

	it('ignores pending replies after a reset', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		await flush();
		t.owner.reset();
		t.reads[0].resolve(snapshot('b'));
		await refresh;
		expect(t.host.show).not.toHaveBeenCalled();
		expect(t.stored()).toBe('a');
		const load = t.owner.load();
		await flush();
		const fresh = snapshot('a');
		t.reads[1].resolve(fresh);
		await expect(load).resolves.toBe(fresh);
	});

	it('returns the accepted snapshot to a later load without another read', async () => {
		const t = setup();
		const first = t.owner.load();
		await flush();
		const data = snapshot('a');
		t.reads[0].resolve(data);
		await first;
		await expect(t.owner.load()).resolves.toBe(data);
		expect(t.reads).toHaveLength(1);
	});

	it('follows a switch made by other code while a refresh is shown', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		await flush();
		t.hold();
		t.reads[0].resolve(snapshot('a'));
		await flush();
		t.store('b');
		const other = t.host.show();
		await flush();
		await t.settle();
		await Promise.all([refresh, other]);
		expect(t.page()?.worksite?.id).toBe('b');
	});

	it('never hands a reload the snapshot of a Worksite that is no longer wanted', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		await flush();
		t.hold();
		t.reads[0].resolve(snapshot('a'));
		await flush();
		t.store('b');
		// The switch's layout load gets there before the refresh's own.
		const other = t.owner.load();
		await flush();
		expect(t.reads).toHaveLength(2);
		const b = snapshot('b');
		t.reads[1].resolve(b);
		await expect(other).resolves.toBe(b);
		await t.settle();
		await refresh;
		expect(t.page()?.worksite?.id).toBe('b');
	});

	it('shares the accepted snapshot with another reload while a refresh is shown', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		await flush();
		t.hold();
		const data = snapshot('a');
		t.reads[0].resolve(data);
		await flush();
		const other = t.host.show();
		await flush();
		await t.settle();
		await Promise.all([refresh, other]);
		expect(t.reads).toHaveLength(1);
		expect(t.page()).toBe(data);
	});

	it('shows nothing after a reset', async () => {
		const t = setup();
		const refresh = t.owner.refresh();
		await flush();
		t.reads[0].resolve(snapshot('a'));
		await refresh;
		t.owner.reset();
		t.showOlder(snapshot('a'));
		await t.owner.afterNavigation();
		expect(t.host.show).toHaveBeenCalledTimes(1);
	});

	it('forgets a pending switch on reset', async () => {
		const t = setup();
		const open = t.owner.open('b');
		await flush();
		t.owner.reset();
		const load = t.owner.load();
		await flush();
		t.reads[0].resolve(snapshot('b'));
		await flush();
		expect(t.reads[1].id).toBe('a');
		const fresh = snapshot('a');
		t.reads[1].resolve(fresh);
		await expect(load).resolves.toBe(fresh);
		await open;
		expect(t.stored()).toBe('a');
	});

	it('keeps the data for a later load after a page change it started was cancelled', async () => {
		const t = setup();
		// Both of its reloads are cancelled before the layout load runs.
		t.host.show.mockResolvedValueOnce().mockResolvedValueOnce();
		const refresh = t.owner.refresh();
		await flush();
		const data = snapshot('a');
		t.reads[0].resolve(data);
		await refresh;
		await expect(t.owner.load()).resolves.toBe(data);
		expect(t.reads).toHaveLength(1);
	});

	it('keeps a switch made before an earlier switch has read', async () => {
		const t = setup();
		const joined = t.owner.open('b');
		await flush();
		const chosen = t.owner.open('c', { goto: '/overview' });
		await flush();
		t.reads[0].resolve(snapshot('b'));
		await flush();
		expect(t.reads[1].id).toBe('c');
		expect(t.page()).toBeUndefined();
		const c = snapshot('c');
		t.reads[1].resolve(c);
		await Promise.all([joined, chosen]);
		expect(t.stored()).toBe('c');
		expect(t.page()).toBe(c);
	});

	it('keeps the later switch when the core answers the earlier one last', async () => {
		const t = setup();
		let answerFirst = () => {};
		t.host.choose.mockImplementationOnce(() => new Promise<void>((done) => (answerFirst = done)));
		const earlier = t.owner.open('b', { goto: '/configuration' });
		const later = t.owner.open('c', { goto: '/overview' });
		await flush();
		const c = snapshot('c');
		t.reads[0].resolve(c);
		await later;
		answerFirst();
		await flush();
		expect(t.reads).toHaveLength(1);
		await earlier;
		expect(t.stored()).toBe('c');
		expect(t.page()).toBe(c);
		expect(t.host.show).not.toHaveBeenCalledWith('/configuration');
	});

	it('still opens the earlier switch when the later one is refused', async () => {
		const t = setup();
		let answerFirst = () => {};
		t.host.choose.mockImplementationOnce(() => new Promise<void>((done) => (answerFirst = done)));
		t.host.choose.mockRejectedValueOnce(new Error('gone'));
		const earlier = t.owner.open('b');
		await expect(t.owner.open('c')).rejects.toThrow('gone');
		answerFirst();
		await flush();
		t.reads[0].resolve(snapshot('b'));
		await earlier;
		expect(t.stored()).toBe('b');
	});

	it('reads the new Worksite even when the read already on its way fails', async () => {
		const t = setup();
		const failing = expect(t.owner.refresh()).rejects.toThrow('offline');
		await flush();
		const open = t.owner.open('b', { goto: '/overview' });
		await flush();
		expect(t.reads).toHaveLength(1);
		t.reads[0].reject(new Error('offline'));
		await failing;
		await flush();
		expect(t.reads[1].id).toBe('b');
		const b = snapshot('b');
		t.reads[1].resolve(b);
		await open;
		expect(t.page()).toBe(b);
		expect(t.stored()).toBe('b');
	});
});
