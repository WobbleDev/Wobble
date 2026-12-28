// Looks for the strings of a private denylist in what a push would publish: the commits' authors,
// committers, messages, file names and file contents, pushed tags, and the name of the branch or tag
// being pushed (WOBBLE_PUSHED_REF). Called by
// check-pushed-leaks.sh. Any failure, Git's included, ends with a non-zero exit, which refuses the
// push. Prints commit ids, file names and counts only, never matched text.
// Usage: node scripts/check-pushed-denylist.mjs <denylist> <rev-list args...>
import { readFileSync } from 'node:fs';
import { changedFiles, contents, git, utf16Text } from './git-content.mjs';

const [denylist, ...range] = process.argv.slice(2);
// One string a line, whichever encoding and line endings the file was saved with.
const saved = readFileSync(denylist);
const entries = (utf16Text(saved) ?? saved.toString('utf8'))
	.replace(/^\uFEFF/, '')
	.split(/\r\n|\r|\n/)
	.filter((line) => line.trim())
	.map((line) => line.toLowerCase());
if (!entries.length) throw new Error('The denylist has no entries.');

const listed = (text) => {
	const lower = text.toLowerCase();
	return entries.some((entry) => lower.includes(entry));
};

let hits = 0;
const hit = (where) => {
	console.error(`pre-push: denylist hit in ${where}`);
	hits++;
};

if (listed(process.env.WOBBLE_PUSHED_REF ?? '')) hit('the name of the branch or tag');

// An annotated tag is published with its own tagger and message, and may point at another tag.
const not = range.indexOf('--not');
for (let object of not < 0 ? range : range.slice(0, not)) {
	while (git(['cat-file', '-t', object]).toString().trim() === 'tag') {
		const tag = git(['cat-file', 'tag', object]).toString('utf8');
		if (listed(tag.slice(tag.indexOf('\ntag ')))) hit(`tag ${object.slice(0, 10)}`);
		object = tag.match(/^object (\w+)/)[1];
	}
}

const commits = git(['rev-list', ...range])
	.toString()
	.split('\n')
	.filter(Boolean);
for (const commit of commits) {
	const short = commit.slice(0, 10);
	const [people, message] = git([
		'log',
		'-1',
		'--no-show-signature',
		'--format=%an <%ae>%n%cn <%ce>%x00%B',
		commit
	])
		.toString('utf8')
		.split('\0');
	if (listed(people)) hit(`author or committer of ${short}`);
	if (listed(message)) hit(`commit message of ${short}`);
}

const files = changedFiles(commits);
const blobs = contents(files.map(({ object }) => object));
for (const { commit, file, object } of files) {
	const short = commit.slice(0, 10);
	// A listed file name is not repeated, here or with a hit in its contents.
	const named = listed(file);
	if (named) hit(`a file name (commit ${short})`);
	const content = blobs.get(object);
	if (listed(content.toString('utf8')) || listed(utf16Text(content) ?? '')) {
		hit(`${named ? 'that file' : file} (commit ${short})`);
	}
}

if (hits) {
	console.error(`pre-push: ${hits} denylist hit(s). Matched text is intentionally not printed.`);
	process.exit(1);
}
