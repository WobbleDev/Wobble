// What Git objects hold, for the guards that must judge commits about to be pushed rather than the
// checked-out files. Replace refs are ignored: a push sends the real objects.
import { execFileSync } from 'node:child_process';

let quiet = false;
/** Keep Git's own error text, which can quote a file name, out of this process's output. */
export const quietGit = () => {
	quiet = true;
};

export const git = (args, input) =>
	execFileSync('git', args, {
		input,
		// With `stdio` named, Node no longer passes Git's stderr on.
		...(quiet && { stdio: 'pipe' }),
		maxBuffer: 1024 * 1024 * 1024,
		env: { ...process.env, GIT_NO_REPLACE_OBJECTS: '1' }
	});

/** The fields of a `-z` listing. */
const fields = (buffer) => buffer.toString('utf8').split('\0').filter(Boolean);

const isFile = (mode) => mode.startsWith('100') || mode === '120000';

/**
 * The files each commit puts into history: added or changed against its parent (a rename counts as
 * an addition), and for a merge, those that match none of its parents.
 */
export function changedFiles(commits) {
	if (!commits.length) return [];
	const listing = fields(
		git(
			['diff-tree', '--stdin', '-r', '-c', '--root', '--no-renames', '--no-abbrev', '-z'],
			commits.join('\n') + '\n'
		)
	);
	const files = [];
	let commit;
	for (let i = 0; i < listing.length; i++) {
		if (!listing[i].startsWith(':')) {
			commit = listing[i].trim();
			continue;
		}
		// One colon, mode and object per parent, then the result's mode and object.
		const parents = listing[i].match(/^:+/)[0].length;
		const columns = listing[i].slice(parents).split(' ');
		const file = listing[++i];
		if (isFile(columns[parents])) files.push({ commit, file, object: columns[2 * parents + 1] });
	}
	return files;
}

const utf16 = { fffe: 'utf-16le', feff: 'utf-16be' };
/** UTF-16 text, which starts with a byte order mark, as a string; undefined for anything else. */
export function utf16Text(buffer) {
	const encoding = utf16[buffer.toString('hex', 0, 2)];
	return encoding && new TextDecoder(encoding).decode(buffer);
}

/** Every file in a commit's tree. */
export function treeFiles(commit) {
	return fields(git(['ls-tree', '-r', '-z', '--full-tree', commit])).flatMap((entry) => {
		const tab = entry.indexOf('\t');
		const [mode, , object] = entry.slice(0, tab).split(' ');
		return isFile(mode) ? [{ commit, file: entry.slice(tab + 1), object }] : [];
	});
}

/** The contents of the objects, by id, read with one Git process. */
export function contents(objects) {
	const ids = [...new Set(objects)];
	const found = new Map();
	if (!ids.length) return found;
	const output = git(['cat-file', '--batch'], ids.join('\n') + '\n');
	let at = 0;
	for (const id of ids) {
		const end = output.indexOf(10, at);
		const [, type, size] = output.toString('utf8', at, end).split(' ');
		// A missing object must stop the push, not pass as an empty file.
		if (type !== 'blob') throw new Error(`Git could not read object ${id}`);
		found.set(id, output.subarray(end + 1, end + 1 + Number(size)));
		at = end + 1 + Number(size) + 1;
	}
	return found;
}
