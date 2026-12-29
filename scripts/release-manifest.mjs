import {
	copyFileSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	statSync,
	writeFileSync
} from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const SEMVER_PATTERN = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const ISO_UTC_PATTERN = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;

/**
 * Parses a plain `x.y.z` semantic version string into `[major, minor, patch]`.
 * Rejects leading `v`, pre-release tags, leading zeros, and whitespace.
 */
export function parseSemver(raw) {
	if (typeof raw !== 'string') {
		throw new Error('Release version must be a string in x.y.z format.');
	}
	const match = SEMVER_PATTERN.exec(raw);
	if (!match) {
		throw new Error(`Invalid release version "${raw}". Expected x.y.z (for example, 0.1.0).`);
	}
	return [Number(match[1]), Number(match[2]), Number(match[3])];
}

/** Numeric tuple comparison: returns -1, 0, or 1. */
export function compareSemver(a, b) {
	const left = Array.isArray(a) ? a : parseSemver(a);
	const right = Array.isArray(b) ? b : parseSemver(b);
	for (let i = 0; i < 3; i += 1) {
		if (left[i] < right[i]) return -1;
		if (left[i] > right[i]) return 1;
	}
	return 0;
}

/**
 * Ensures `nextVersion` is a valid `x.y.z` strictly higher than `latestTag` (if any).
 * Accepts an empty or null `latestTag` for the first release.
 */
export function assertVersionHigher(nextVersion, latestTag) {
	parseSemver(nextVersion);
	if (latestTag === null || latestTag === undefined || String(latestTag).trim() === '') {
		return nextVersion;
	}
	const cleanedLatest = String(latestTag).trim().replace(/^v/, '');
	parseSemver(cleanedLatest);
	if (compareSemver(nextVersion, cleanedLatest) <= 0) {
		throw new Error(
			`Release version ${nextVersion} must be higher than the latest release (${cleanedLatest}).`
		);
	}
	return nextVersion;
}

/**
 * Stamps `version` into Cargo.toml ([workspace.package]), src-tauri/tauri.conf.json, and package.json.
 */
export function stampVersionFiles(rootDir, version) {
	parseSemver(version);

	const cargoPath = path.join(rootDir, 'Cargo.toml');
	const cargoText = readFileSync(cargoPath, 'utf8');
	const cargoSectionPattern = /(\[workspace\.package\][\s\S]*?^version\s*=\s*")[^"]+(")/m;
	if (!cargoSectionPattern.test(cargoText)) {
		throw new Error(`Could not find [workspace.package] version in ${cargoPath}.`);
	}
	writeFileSync(cargoPath, cargoText.replace(cargoSectionPattern, `$1${version}$2`));

	const tauriPath = path.join(rootDir, 'src-tauri', 'tauri.conf.json');
	const tauriJson = JSON.parse(readFileSync(tauriPath, 'utf8'));
	if (typeof tauriJson.version !== 'string') {
		throw new Error(`Could not find version in ${tauriPath}.`);
	}
	tauriJson.version = version;
	writeFileSync(tauriPath, `${JSON.stringify(tauriJson, null, '\t')}\n`);

	const pkgPath = path.join(rootDir, 'package.json');
	const pkgJson = JSON.parse(readFileSync(pkgPath, 'utf8'));
	if (typeof pkgJson.version !== 'string') {
		throw new Error(`Could not find version in ${pkgPath}.`);
	}
	pkgJson.version = version;
	writeFileSync(pkgPath, `${JSON.stringify(pkgJson, null, '\t')}\n`);
}

function assertNonEmptyFile(filePath, label) {
	let stats;
	try {
		stats = statSync(filePath);
	} catch {
		throw new Error(`Missing required release file (${label}): ${filePath}`);
	}
	if (!stats.isFile() || stats.size === 0) {
		throw new Error(`Release file (${label}) is missing or empty: ${filePath}`);
	}
}

function findSingleBySuffix(dir, suffix, label) {
	let entries;
	try {
		entries = readdirSync(dir);
	} catch {
		throw new Error(`Release directory for ${label} does not exist: ${dir}`);
	}
	const matches = entries.filter((name) => name.endsWith(suffix)).sort();
	if (matches.length !== 1) {
		throw new Error(
			`Expected exactly one ${label} (*${suffix}) in ${dir}, found ${matches.length}.`
		);
	}
	const fullPath = path.join(dir, matches[0]);
	assertNonEmptyFile(fullPath, label);
	return { filename: matches[0], fullPath };
}

/**
 * Locates and validates the `.dmg`, `.app.tar.gz`, and `.app.tar.gz.sig` build artifacts.
 */
export function findReleaseArtifacts({ dmgDir, macosDir }) {
	const dmg = findSingleBySuffix(dmgDir, '.dmg', 'DMG installer');
	const tarball = findSingleBySuffix(macosDir, '.app.tar.gz', 'updater tarball');
	const sigFilename = `${tarball.filename}.sig`;
	const sigFullPath = path.join(macosDir, sigFilename);
	assertNonEmptyFile(sigFullPath, 'updater signature');
	return {
		dmg,
		tarball,
		signature: { filename: sigFilename, fullPath: sigFullPath }
	};
}

/**
 * Builds the plain-text release notes, always including macOS first-open instructions.
 */
export function buildReleaseNotes(extraNotes = '') {
	const trimmed = typeof extraNotes === 'string' ? extraNotes.trim() : '';
	const openAnyway = [
		'First time opening Wobble on macOS',
		'Wobble is not notarized with Apple yet. After dragging Wobble to Applications, open it once; if macOS blocks it, open System Settings > Privacy & Security > Open Anyway.'
	].join('\n');
	return trimmed ? `${trimmed}\n\n${openAnyway}` : openAnyway;
}

/**
 * Builds the Tauri v2 static updater manifest (`latest.json`) for `darwin-aarch64`.
 */
export function buildLatestJson({ version, notes, pubDate, repo, tarballFilename, signaturePath }) {
	parseSemver(version);
	if (!ISO_UTC_PATTERN.test(pubDate)) {
		throw new Error(`Invalid pub_date "${pubDate}". Expected YYYY-MM-DDTHH:MM:SSZ.`);
	}
	if (!repo || !/^[^/\s]+\/[^/\s]+$/.test(repo)) {
		throw new Error(`Invalid repository "${repo}". Expected owner/name.`);
	}
	if (!tarballFilename || tarballFilename.includes('/') || tarballFilename.includes('\\')) {
		throw new Error(`Invalid tarball filename "${tarballFilename}".`);
	}
	assertNonEmptyFile(signaturePath, 'updater signature');
	const signature = readFileSync(signaturePath, 'utf8').trim();
	if (!signature) {
		throw new Error(`Updater signature file is blank: ${signaturePath}`);
	}

	const url = `https://github.com/${repo}/releases/download/v${version}/${encodeURIComponent(tarballFilename)}`;
	return {
		version,
		notes: typeof notes === 'string' ? notes : '',
		pub_date: pubDate,
		platforms: {
			'darwin-aarch64': {
				signature,
				url
			}
		}
	};
}

function parseFlags(args) {
	const flags = {};
	for (let i = 0; i < args.length; i += 1) {
		const arg = args[i];
		if (arg.startsWith('--')) {
			flags[arg.slice(2)] = args[i + 1] ?? '';
			i += 1;
		}
	}
	return flags;
}

function runCli(argv) {
	const [command, ...rest] = argv;
	const flags = parseFlags(rest);
	if (command === 'check-version') {
		const valid = assertVersionHigher(flags.version, flags.latest ?? '');
		console.log(`Version ${valid} is valid.`);
		return;
	}
	if (command === 'stamp-version') {
		stampVersionFiles(flags.root || process.cwd(), flags.version);
		console.log(`Stamped version ${flags.version}.`);
		return;
	}
	if (command === 'write-manifest') {
		const version = parseSemver(flags.version) && flags.version;
		const artifacts = findReleaseArtifacts({
			dmgDir: flags['dmg-dir'],
			macosDir: flags['macos-dir']
		});
		const pubDate = flags['pub-date'] || new Date().toISOString().replace(/\.\d{3}Z$/, 'Z');
		const notes = buildReleaseNotes(flags.notes || '');
		const latest = buildLatestJson({
			version,
			notes,
			pubDate,
			repo: flags.repo || 'WobbleDev/wobble',
			tarballFilename: artifacts.tarball.filename,
			signaturePath: artifacts.signature.fullPath
		});
		const stagingDir = flags['out-dir'];
		if (!stagingDir) {
			throw new Error('Missing --out-dir for write-manifest.');
		}
		mkdirSync(stagingDir, { recursive: true });
		copyFileSync(artifacts.dmg.fullPath, path.join(stagingDir, artifacts.dmg.filename));
		copyFileSync(artifacts.tarball.fullPath, path.join(stagingDir, artifacts.tarball.filename));
		copyFileSync(artifacts.signature.fullPath, path.join(stagingDir, artifacts.signature.filename));
		writeFileSync(path.join(stagingDir, 'latest.json'), `${JSON.stringify(latest, null, 2)}\n`);
		writeFileSync(path.join(stagingDir, 'release-notes.md'), `${notes}\n`);
		console.log(`Staged release artifacts for v${version} in ${stagingDir}.`);
		return;
	}
	throw new Error(`Unknown command "${command ?? ''}".`);
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
	try {
		runCli(process.argv.slice(2));
	} catch (error) {
		console.error(error instanceof Error ? error.message : String(error));
		process.exit(1);
	}
}
