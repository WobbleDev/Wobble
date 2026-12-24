// Shared by the hashed-denylist tools. The private denylist never enters this repo, and neither do
// its hashes: they come from a GitHub Actions secret. A pattern is reduced to its tokens (lowercase
// letters and digits, accents removed, everything else a separator) and the SHA-256 of the token
// sequence is compared with the same hash of every run of up to MAX_TOKENS tokens in the scanned
// text. Both the spaced form ("ada lovelace") and the joined form ("adalovelace") are hashed, and
// the text is also tokenized with camelCase boundaries split ("AdaLovelace"), so the usual ways of
// writing a name in code are covered. A joined form is also looked for in any run of tokens, one
// included, so "adalovelace" matches too. Matching is on whole tokens, not substrings.
import { createHash } from 'node:crypto';

export const MAX_TOKENS = 8;
const HASH_LENGTH = 20;
/** A shorter name is only matched as a whole word: glued, it would turn up inside ordinary words. */
const GLUED_MIN = 6;
/** Nor is a longer one: without a limit, one long unbroken string (base64, say) would stall the scan. */
export const GLUED_MAX = 64;
const SALT = 'wobble-denylist-v1\0';

const TOKEN = /[\p{L}\p{N}]+/gu;

export function tokenize(text, { splitCamel = false } = {}) {
	let s = text.normalize('NFKD').replace(/\p{M}+/gu, '');
	if (splitCamel) {
		s = s
			.replace(/([\p{Ll}\p{N}])(\p{Lu})/gu, '$1 $2')
			.replace(/(\p{Lu})(\p{Lu}\p{Ll})/gu, '$1 $2');
	}
	return s.toLowerCase().match(TOKEN) ?? [];
}

const digest = (s) =>
	createHash('sha256')
		.update(SALT + s)
		.digest('hex')
		.slice(0, HASH_LENGTH);

/** The "n:hash" entries one denylist line produces, or null when it has no usable tokens. */
export function entriesForPattern(line) {
	const tokens = tokenize(line);
	if (tokens.length === 0 || tokens.length > MAX_TOKENS) return null;
	const n = tokens.length;
	const forms = new Set([tokens.join(' '), tokens.join('')]);
	return [...forms].map((form) => `${n}:${digest(form)}`);
}

/**
 * Parses the secret's value (one "n:hash" per line) into a matcher. `invalid` counts the non-empty
 * lines that are not entries, which mean the value was cut short or is something else.
 */
export function buildMatcher(secretText) {
	const byLength = new Map();
	const all = new Set();
	let invalid = 0;
	for (const raw of secretText.split(/\r?\n/)) {
		const line = raw.trim();
		if (!line) continue;
		const m = /^([1-9]):([0-9a-f]{20})$/.exec(line);
		if (!m) {
			invalid++;
			continue;
		}
		const n = Number(m[1]);
		if (!byLength.has(n)) byLength.set(n, new Set());
		byLength.get(n).add(m[2]);
		all.add(m[2]);
	}
	const longest = Math.max(0, ...byLength.keys());
	// Files repeat their words, so most runs are hashed once.
	const seen = new Map();
	const hashed = (s) => {
		let found = seen.get(s);
		// A Map holds at most 2^24 entries.
		if (seen.size > 4e6) seen.clear();
		if (found === undefined) seen.set(s, (found = digest(s)));
		return found;
	};

	/** Whether a listed name starts at token `i` or inside it, and ends inside a later part of the run. */
	function gluedMatch(tokens, i) {
		const first = tokens[i];
		for (let from = 0; from < first.length; from++) {
			let joined = '';
			for (let n = 1; n <= longest && i + n <= tokens.length; n++) {
				const token = n === 1 ? first.slice(from) : tokens[i + n - 1];
				const most = Math.min(token.length, GLUED_MAX - joined.length);
				for (let to = Math.max(1, GLUED_MIN - joined.length); to <= most; to++) {
					if (all.has(hashed(joined + token.slice(0, to)))) return true;
				}
				joined += token;
				if (joined.length >= GLUED_MAX) break;
			}
		}
		return false;
	}

	function tokensMatch(tokens, glued) {
		for (let i = 0; i < tokens.length; i++) {
			if (glued && gluedMatch(tokens, i)) return true;
			let joined = '';
			for (let n = 1; n <= longest && i + n <= tokens.length; n++) {
				joined += tokens[i + n - 1];
				// A joined hash has no spaces, so it can only be the joined form of some entry.
				if (all.has(hashed(joined))) return true;
				if (n > 1 && byLength.get(n)?.has(hashed(tokens.slice(i, i + n).join(' ')))) return true;
			}
		}
		return false;
	}

	/**
	 * Whether one line of text (or a path, or a commit field) holds a denylisted run of tokens. With
	 * `glued`, also one stuck to other letters or digits. That is slower, so it is for what a change
	 * adds, not for the whole tree.
	 */
	function lineMatches(line, { glued = false } = {}) {
		if (all.size === 0) return false;
		const plain = tokenize(line);
		if (tokensMatch(plain, glued)) return true;
		const camel = tokenize(line, { splitCamel: true });
		return camel.length !== plain.length && tokensMatch(camel, false);
	}

	const size = [...byLength.values()].reduce((sum, set) => sum + set.size, 0);
	return { size, invalid, lineMatches };
}
