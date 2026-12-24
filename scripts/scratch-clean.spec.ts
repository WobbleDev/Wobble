import { spawnSync } from 'node:child_process';
import {
	copyFileSync,
	existsSync,
	linkSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	renameSync,
	rmSync,
	statSync,
	symlinkSync,
	utimesSync,
	writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { cleanScratch } from './scratch-clean.ts';

const day = 86_400_000;
let root: string;
let scratch: string;

beforeEach(() => {
	root = mkdtempSync(join(tmpdir(), 'wobble-scratch-'));
	scratch = join(root, '.scratch');
});
afterEach(() => rmSync(root, { recursive: true, force: true }));

function document(relative: string) {
	const path = join(scratch, relative);
	mkdirSync(dirname(path), { recursive: true });
	writeFileSync(path, 'sample');
	return path;
}

it('leaves an absent tree alone and lets setup run again without removing expired files', () => {
	expect(cleanScratch(root, '--apply')).toEqual([]);
	expect(existsSync(scratch)).toBe(false);
	cleanScratch(root, '--init');
	expect(readdirSync(scratch).sort()).toEqual([
		'active',
		'archive',
		'inbox',
		'overnight',
		'preserved'
	]);
	const old = document('archive/old.md');
	cleanScratch(root, '--init', Date.now() + 60 * day);
	expect(existsSync(old)).toBe(true);
});

it('previews and expires only direct archived Markdown after 14 days and dated reports after 30', () => {
	const archive = document('archive/finished.md');
	const report = document('overnight/2020-02-29.md');
	const now = Date.now() + 1000;
	const retained = [
		'inbox/unread.md',
		'active/work.md',
		'preserved/notes.md',
		'325-preserved/notes.md',
		'plans/plan.md',
		'loose.md',
		'archive/.hidden.md',
		'archive/data.sqlite',
		'archive/folder/notes.md',
		'overnight/flakes.md',
		'overnight/2020-02-30.md',
		'overnight/2020-01-01-evening.md',
		'overnight/2999-01-01.md'
	].map(document);
	expect(cleanScratch(root, '--apply', now + 13 * day)).toEqual([]);
	const preview = cleanScratch(root, '--dry-run', now + 14 * day);
	expect(preview).toEqual([join('.scratch', 'archive', 'finished.md')]);
	expect(existsSync(archive)).toBe(true);
	expect(cleanScratch(root, '--apply', now + 14 * day)).toEqual(preview);
	expect(existsSync(archive)).toBe(false);
	expect(cleanScratch(root, '--apply', now + 29 * day)).toEqual([]);
	expect(cleanScratch(root, '--apply', now + 30 * day)).toEqual([
		join('.scratch', 'overnight', '2020-02-29.md')
	]);
	expect(existsSync(report)).toBe(false);
	expect(cleanScratch(root, '--apply', now + 30 * day)).toEqual([]);
	for (const path of retained) expect(existsSync(path)).toBe(true);
});

it('protects a newly archived old draft and restarts retention on edits', () => {
	cleanScratch(root, '--init');
	const draft = document('active/long-running.md');
	utimesSync(draft, 1, 1);
	const archived = join(scratch, 'archive', 'long-running.md');
	renameSync(draft, archived);
	const start = statSync(archived).ctimeMs;
	expect(cleanScratch(root, '--apply', start + 14 * day - 1)).toEqual([]);
	const updated = new Date(start + 10 * day);
	utimesSync(archived, updated, updated);
	expect(cleanScratch(root, '--apply', start + 20 * day)).toEqual([]);
	expect(existsSync(archived)).toBe(true);
});

it('skips links and refuses symlinked cleanup folders before deleting anything', () => {
	const protectedFile = document('preserved/2020-01-01.md');
	const old = document('archive/old.md');
	const later = Date.now() + 60 * day;
	symlinkSync(protectedFile, join(scratch, 'archive', 'linked.md'));
	linkSync(protectedFile, join(scratch, 'archive', 'hard.md'));
	expect(cleanScratch(root, '--dry-run', later)).toEqual([join('.scratch', 'archive', 'old.md')]);
	symlinkSync(dirname(protectedFile), join(scratch, 'overnight'), 'dir');
	expect(() => cleanScratch(root, '--apply', later)).toThrow('real directory');
	expect(existsSync(old)).toBe(true);
	expect(existsSync(protectedFile)).toBe(true);
	renameSync(scratch, join(root, 'saved'));
	symlinkSync(join(root, 'saved'), scratch, 'dir');
	expect(() => cleanScratch(root, '--apply', later)).toThrow('real directory');
});

it('defaults to a dry run, rejects ambiguous flags and uses the checkout containing the script', () => {
	const script = join(root, 'scripts', 'scratch-clean.ts');
	mkdirSync(dirname(script));
	copyFileSync('scripts/scratch-clean.ts', script);
	const run = (...args: string[]) =>
		spawnSync(process.execPath, [script, ...args], {
			cwd: dirname(script),
			encoding: 'utf8'
		});
	expect(run().stdout).toContain('Dry run');
	expect(run('--apply', '--dry-run').status).toBe(2);
	expect(run('--init').status).toBe(0);
	expect(existsSync(join(scratch, 'inbox'))).toBe(true);
});
