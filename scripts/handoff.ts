#!/usr/bin/env node
// `npm run handoff`: what a session taking over this checkout needs first, read from Git and
// the newest verification record (scripts/verify-record.ts). Prints at most 45 lines and saves
// nothing. The goal and the open decisions stay in the issue.
// Needs a Node that strips TypeScript types (22.18+ or 24).
// Usage: npm run handoff [-- --note "<the unresolved decision>"]
import { spawnSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { mainBase, mainRef } from './main-base.ts';
import { leftToCiLines, recordState, snapshot, type VerifyRecord } from './verify-record.ts';

const recordDir = join('test-results', 'verify');

// Strict: without its `--`, npm keeps `--note` and passes only the text, which must not be lost.
const { note } = parseArgs({ options: { note: { type: 'string' } } }).values;

const git = (...args: string[]) => {
	const run = spawnSync('git', args, { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
	if (run.status !== 0) throw new Error(`git ${args.join(' ')}: ${run.stderr}`);
	return run.stdout;
};
const attempt = <T>(read: () => T): T | null => {
	try {
		return read();
	} catch {
		return null;
	}
};
const paths = (...args: string[]) =>
	git(...args, '-z')
		.split('\0')
		.filter(Boolean);
const oneLine = (text: string) => text.replace(/\s+/g, ' ').trim();
const listed = (files: string[], most: number, indent: string) => [
	...files.slice(0, most).map((file) => indent + oneLine(file)),
	...(files.length > most ? [`${indent}and ${files.length - most} more`] : [])
];
const time = (iso: string) => `${iso.slice(0, 19).replace('T', ' ')} UTC`;

/** The record of the run that started last. Older records, with no fingerprint, date nothing. */
function newestRecord(): VerifyRecord | undefined {
	const names = attempt(() => readdirSync(recordDir)) ?? [];
	return names
		.filter((name) => name.startsWith('verify-') && name.endsWith('.json'))
		.map((name) => JSON.parse(readFileSync(join(recordDir, name), 'utf8')) as VerifyRecord)
		.filter((record) => record.fingerprint)
		.sort((a, b) => b.startedAt.localeCompare(a.startedAt))[0];
}

/**
 * Every file that differs from what a run checked, or `null` if Git cannot say. An unfinished
 * run has no end tree, so it is compared from its start.
 */
function changedSince(record: VerifyRecord, present: string | null): string[] | null {
	const { start, end } = record.fingerprint;
	if (!start || !present) return null;
	const between = (from: string, to: string) =>
		paths('diff', '--name-only', '--no-renames', from, to);
	// Git may have pruned the run's trees since.
	return attempt(() =>
		[
			...new Set([
				...record.writtenDuringRun,
				...(end ? [...between(start, end), ...between(end, present)] : between(start, present))
			])
		].sort()
	);
}

function resultLines(record: VerifyRecord | undefined): string[] {
	if (!record) {
		return [
			`Last result: none, there is no record in ${recordDir}/`,
			'First failure: unknown, nothing is recorded'
		];
	}
	const present = snapshot('.')?.tree ?? null;
	const state = recordState(record, present);
	const failure = record.firstFailure;
	const headline = {
		passed: 'current, passed',
		failed: 'current, failed',
		unfinished: 'unfinished',
		'out of date': `out of date (the checks ${failure ? 'failed' : 'passed'}, but the files changed)`
	}[state];
	const when = record.finishedAt
		? `finished ${time(record.finishedAt)}`
		: `started ${time(record.startedAt)}`;
	const checks = record.results.map(({ check, status }) => `${check} ${status}`);
	const lines = [
		`Last result: ${headline}${record.selection.leftToCi?.length ? ' (PARTIAL)' : ''}, ${when}`,
		`  Checks: ${checks.join(', ') || 'none selected'}`,
		...leftToCiLines(record).map((line) => `  ${line}`)
	];
	if (state === 'out of date' || state === 'unfinished') {
		const files = changedSince(record, present);
		if (!files) lines.push('  Changed since: Git cannot say which files');
		else if (files.length > 0) {
			lines.push(`  Changed since (${files.length}):`, ...listed(files, 8, '    '));
		}
	}
	if (!failure) {
		lines.push(
			state === 'unfinished'
				? 'First failure: none recorded, the run did not finish'
				: 'First failure: none in that run'
		);
		return lines;
	}
	lines.push(`First failure: ${failure.check}`);
	if (failure.file) {
		lines.push(`  Test: e2e/${failure.file} ${oneLine(failure.title ?? '')}`);
	}
	lines.push(`  Re-run: ${failure.rerun}`, `  Log: ${failure.log}`);
	return lines;
}

// Paths in the record, and in what Git lists, are relative to the repository root.
process.chdir(git('rev-parse', '--show-toplevel').trim());

const shared = mainBase();
const base = shared ?? 'HEAD';
const changed = [
	...new Set([
		...paths('diff', '--name-only', '--no-renames', base),
		...paths('ls-files', '--others', '--exclude-standard')
	])
].sort();

console.log(
	[
		`Branch: ${git('branch', '--show-current').trim() || 'none (detached HEAD)'}`,
		`Commit: ${git('log', '-1', '--format=%h %s').trim()}`,
		`Base: ${shared ? `${shared.slice(0, 12)}, where this leaves ${mainRef}` : `HEAD, no common commit with ${mainRef}`}`,
		`Changed and new files (${changed.length}):`,
		...listed(changed, 20, '  '),
		...resultLines(newestRecord()),
		`Unresolved decision: ${oneLine(note ?? '') || 'none given, check the issue'}`
	].join('\n')
);
