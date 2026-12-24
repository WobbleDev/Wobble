#!/usr/bin/env node
// CI check: fails when a change would publish a string from the private denylist. It reads the files
// and paths of the checked commit, every file each commit of the range adds or changes (one removed
// again later stays in history), those commits' authors, committers and messages, and, with --pr,
// the pull request's title, branch name, description and comments. The denylist is known only as
// hashes, in the DENYLIST_HASHES secret (see scripts/make-denylist-hashes.mjs). This repository is
// public, so a failure prints one total: never matched text, a hash, or where a hit is.
// What a change adds is also searched for names stuck to other text; the rest of the tree only for
// whole words. Every run first plants a made-up name in a throwaway repository and fails unless it
// is caught.
// Usage: node scripts/check-denylist-hashes.mjs [--range <base..head>] [--pr <number>]
//          [--allow-missing] [--where]
//   DENYLIST_HASHES   the secret's value (environment only, never an argument)
//   --range           the commits to read (without it, only the files of HEAD)
//   --pr              read this pull request's text too (GITHUB_REPOSITORY and GITHUB_TOKEN)
//   --allow-missing   pass with a warning when there are no hashes. For fork and Dependabot PRs,
//                     which get no secrets; anywhere else a missing secret fails.
//   --where           also say what kind of thing hit, and list files, lines and commits. Never in CI.
import { execFileSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { parseArgs } from 'node:util';
import { buildMatcher, entriesForPattern } from './denylist-hash.mjs';
import { changedFiles, contents, git, quietGit, treeFiles } from './git-content.mjs';

// A made-up name and its entries as first written. If this has to change, the secret must be set again.
const FIXED_NAME = 'Ｚorvïn Q. Plumbwick-Test 99';
const FIXED_ENTRIES = '5:9df8266cb35bd5c375c2,5:be629a6e82b4975a722e';

/** Reads the repository in the working directory, and returns the hits and how much was read. */
function scan(matcher, range, texts) {
	const head = range ? range.split('..').pop() : 'HEAD';
	const commits = range ? git(['rev-list', range]).toString().split('\n').filter(Boolean) : [];
	// One entry for each content a path has had, the checked commit's own first.
	const files = new Map();
	const changed = changedFiles(commits);
	const added = new Set(changed.map(({ object, file }) => `${object} ${file}`));
	for (const found of [...treeFiles(head), ...changed]) {
		const key = `${found.object} ${found.file}`;
		if (!files.has(key)) files.set(key, found);
	}
	const blobs = contents([...files.values()].map(({ object }) => object));
	const paths = new Set();
	const badPaths = new Set();
	const lines = [];
	for (const { commit, file, object } of files.values()) {
		const glued = { glued: added.has(`${object} ${file}`) };
		paths.add(file);
		if (matcher.lineMatches(file, glued)) badPaths.add(file);
		blobs
			.get(object)
			.toString('utf8')
			.split('\n')
			.forEach((line, i) => {
				if (matcher.lineMatches(line, glued)) lines.push({ commit, file, line: i + 1 });
			});
	}
	// Read whole, not line by line: prose is wrapped, which can put a name on two lines.
	const badCommits = commits.filter((sha) =>
		matcher.lineMatches(
			git(['log', '-1', '--no-show-signature', '--format=%an%n%ae%n%cn%n%ce%n%B', sha]).toString(
				'utf8'
			),
			{ glued: true }
		)
	);
	const badTexts = texts.filter((text) => matcher.lineMatches(text, { glued: true }));
	return {
		read: { files: files.size, paths: paths.size, commits: commits.length, texts: texts.length },
		lines,
		badPaths,
		badCommits,
		badTexts: badTexts.length,
		counts: [lines.length, badPaths.size, badCommits.length, badTexts.length]
	};
}

/**
 * Plants a made-up name, new on every run, in each kind of thing `scan` reads, and says whether all
 * of them were found. It goes through the same code as the real scan, with the real hashes loaded.
 */
function canaryCaught(secret) {
	const word = () => `zz${randomBytes(6).toString('hex')}`;
	const [first, last] = [word(), word()];
	const name = `${first} ${last}`;
	const matcher = buildMatcher([secret, ...entriesForPattern(name)].join('\n'));
	// The secret was made by an earlier copy of the hashing. If the hashing changes, the secret matches
	// nothing, and the planted name, hashed by the new copy, would not show it.
	if (entriesForPattern(FIXED_NAME).join() !== FIXED_ENTRIES) return false;
	const fixed = buildMatcher(FIXED_ENTRIES.replace(',', '\n'));
	if (!fixed.lineMatches(FIXED_NAME)) return false;

	const back = process.cwd();
	// A Git hook's GIT_* variables would point these commands at the real repository.
	const saved = Object.entries(process.env).filter(([key]) => key.startsWith('GIT_'));
	for (const [key] of saved) delete process.env[key];
	const dir = mkdtempSync(join(tmpdir(), 'denylist-canary-'));
	const run = (args, env = {}) =>
		execFileSync('git', args, {
			cwd: dir,
			stdio: ['ignore', 'pipe', 'ignore'],
			env: {
				...process.env,
				GIT_CONFIG_GLOBAL: '/dev/null',
				GIT_CONFIG_NOSYSTEM: '1',
				GIT_AUTHOR_NAME: 'Canary',
				GIT_AUTHOR_EMAIL: 'canary@example.test',
				GIT_COMMITTER_NAME: 'Canary',
				GIT_COMMITTER_EMAIL: 'canary@example.test',
				...env
			}
		});
	const commit = (message, files = {}, env = {}) => {
		for (const [file, content] of Object.entries(files)) {
			mkdirSync(dirname(join(dir, file)), { recursive: true });
			writeFileSync(join(dir, file), content);
		}
		run(['add', '--all']);
		run(['commit', '--quiet', '--allow-empty', '--no-verify', '-m', message], env);
	};
	try {
		run(['init', '--quiet']);
		// Not touched again, so it is only in the final tree and matched as whole words, camelCase too.
		const capital = (part) => part[0].toUpperCase() + part.slice(1);
		commit('base', { 'old.ts': `get${capital(first)}${capital(last)}Row\n` });
		const base = run(['rev-parse', 'HEAD']).toString().trim();
		commit('add', { 'kept.txt': `${name}\n`, 'gone.txt': `x\n${first}${last}@example.test\n` });
		rmSync(join(dir, 'gone.txt'));
		commit('remove', { [`${first}-${last}.txt`]: 'nothing\n' });
		commit(`about\n\nwrapped after x${first}\n${last}s`);
		commit('author', {}, { GIT_AUTHOR_NAME: name });
		commit('committer', {}, { GIT_COMMITTER_EMAIL: `${first}.${last}@example.test` });
		// Glued to what is around it, as in a database file, and only in a merge's own changes.
		const side = run(['commit-tree', 'HEAD^{tree}', '-p', 'HEAD~1', '-m', 'side'])
			.toString()
			.trim();
		run(['merge', '--quiet', '--no-commit', '-s', 'ours', side]);
		const padding = ' '.repeat(3_000_000);
		commit('merge', { 'merged.bin': `\0${padding}id${first} ${last}2026\0` });
		rmSync(join(dir, 'merged.bin'));
		commit('remove again');
		process.chdir(dir);
		const { counts } = scan(matcher, `${base}..HEAD`, [`A description\nnaming x${name}s.`]);
		// The old, kept, removed and merged files, the file name, three commits and the one text.
		return counts.join() === '4,1,3,1';
	} finally {
		process.chdir(back);
		for (const [key, value] of saved) process.env[key] = value;
		rmSync(dir, { recursive: true, force: true });
	}
}

/** The pull request's title, branch, description and our own comments, as they are now. */
async function pullRequestTexts(number) {
	const {
		GITHUB_API_URL = 'https://api.github.com',
		GITHUB_REPOSITORY,
		GITHUB_TOKEN
	} = process.env;
	const get = async (path) => {
		const response = await fetch(`${GITHUB_API_URL}/repos/${GITHUB_REPOSITORY}/${path}`, {
			headers: {
				accept: 'application/vnd.github+json',
				...(GITHUB_TOKEN && { authorization: `Bearer ${GITHUB_TOKEN}` })
			}
		});
		if (!response.ok) throw new Error(`GitHub answered ${response.status}`);
		return response.json();
	};
	const pr = await get(`pulls/${number}`);
	const texts = [pr.title, pr.head.ref, pr.body ?? ''];
	// Anyone can comment on a public repository. Reading only our own keeps a stranger from turning
	// the check red, or from using it to test guesses at what is on the list.
	const ours = new Set(['OWNER', 'MEMBER', 'COLLABORATOR']);
	for (const list of [
		`issues/${number}/comments`,
		`pulls/${number}/comments`,
		`pulls/${number}/reviews`
	]) {
		for (let page = 1; ; page++) {
			const found = await get(`${list}?per_page=100&page=${page}`);
			texts.push(...found.filter((c) => ours.has(c.author_association)).map((c) => c.body ?? ''));
			if (found.length < 100) break;
		}
	}
	return texts.filter(Boolean);
}

const notice = (kind, text) =>
	console.log(process.env.GITHUB_ACTIONS ? `::${kind} title=Denylist check::${text}` : text);
const fail = (text) => {
	console.error(`denylist: ${text}`);
	process.exit(1);
};

async function main() {
	quietGit();
	const { values } = parseArgs({
		options: {
			range: { type: 'string' },
			pr: { type: 'string' },
			'allow-missing': { type: 'boolean' },
			where: { type: 'boolean' }
		}
	});
	if (values.pr && !values.range) fail('a pull request needs --range, or its commits go unread.');
	if (git(['rev-parse', '--is-shallow-repository']).toString().trim() !== 'false') {
		fail('this clone is shallow, so commits could go unread.');
	}
	const secret = process.env.DENYLIST_HASHES ?? '';
	const matcher = buildMatcher(secret);
	if (!canaryCaught(secret)) fail('the planted made-up name was not caught. The check is broken.');
	console.log('denylist: self-test passed, a made-up name was caught everywhere it was planted.');

	if (matcher.invalid) {
		fail(`${matcher.invalid} line(s) of DENYLIST_HASHES are not hash entries. Set it again.`);
	}
	if (matcher.size === 0) {
		if (!values['allow-missing']) fail('DENYLIST_HASHES is not set, so nothing could be checked.');
		notice(
			'warning',
			'NOT CHECKED: fork and Dependabot pull requests get no secrets, so the names list was not used.'
		);
		return;
	}

	const texts = values.pr ? await pullRequestTexts(values.pr) : [];
	const { read, lines, badPaths, badCommits, badTexts, counts } = scan(
		matcher,
		values.range,
		texts
	);
	console.log(`denylist: ${matcher.size} hash entries.`);
	console.log(
		`denylist: read ${read.files} file versions under ${read.paths} paths, ${read.commits} commits and ${read.texts} pull request texts.`
	);
	if (counts.every((n) => n === 0)) {
		console.log('denylist: clean.');
		return;
	}
	// One total: which kind it was would help a reader of the public log to find it.
	const total = counts.reduce((sum, n) => sum + n, 0);
	console.error(
		`denylist: FAILED. ${total} hit(s). Matched text is never printed; to find where, run with --where on your own computer.`
	);
	if (values.where) {
		console.error(
			`  ${lines.length} line(s) in files, ${badPaths.size} file name(s), ${badCommits.length} commit(s), ${badTexts} pull request text(s)`
		);
		for (const { commit, file, line } of lines) {
			const at = commit.slice(0, 10);
			// A listed file name is not repeated.
			const named = badPaths.has(file) ? 'a file whose name hits' : file;
			console.error(`  ${named}: line ${line} (${at})`);
		}
		for (const sha of badCommits) console.error(`  commit ${sha.slice(0, 10)}`);
	}
	process.exitCode = 1;
}

// An error from Git or the network can carry file text, so only its short reason is printed.
main().catch((error) => fail(`could not finish (${error.code ?? error.status ?? error.name}).`));
