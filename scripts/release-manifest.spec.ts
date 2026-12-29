import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import {
	assertVersionHigher,
	buildLatestJson,
	buildReleaseNotes,
	compareSemver,
	findReleaseArtifacts,
	parseSemver,
	stampVersionFiles
} from './release-manifest.mjs';

const tempDirs: string[] = [];

function makeTempDir(prefix: string): string {
	const dir = mkdtempSync(path.join(os.tmpdir(), prefix));
	tempDirs.push(dir);
	return dir;
}

afterEach(() => {
	while (tempDirs.length > 0) {
		const dir = tempDirs.pop();
		if (dir) rmSync(dir, { recursive: true, force: true });
	}
});

describe('release version validation', () => {
	it('parses valid x.y.z versions and rejects malformed strings', () => {
		expect(parseSemver('0.1.0')).toEqual([0, 1, 0]);
		expect(parseSemver('12.34.56')).toEqual([12, 34, 56]);
		for (const bad of ['v0.1.0', '0.1', '01.0.0', '0.1.0-beta.1', '0.1.0; rm -rf /', '']) {
			expect(() => parseSemver(bad)).toThrow();
		}
	});

	it('compares versions numerically and rejects equal or lower versions', () => {
		expect(compareSemver('0.10.0', '0.2.0')).toBe(1);
		expect(compareSemver('0.1.0', '0.1.0')).toBe(0);
		expect(compareSemver('0.1.0', '0.2.0')).toBe(-1);

		expect(assertVersionHigher('0.1.0', '')).toBe('0.1.0');
		expect(assertVersionHigher('0.1.0', null)).toBe('0.1.0');
		expect(assertVersionHigher('0.2.0', 'v0.1.0')).toBe('0.2.0');
		expect(assertVersionHigher('0.10.0', 'v0.2.0')).toBe('0.10.0');

		expect(() => assertVersionHigher('0.1.0', 'v0.1.0')).toThrow(/must be higher/);
		expect(() => assertVersionHigher('0.1.0', '0.1.0')).toThrow(/must be higher/);
		expect(() => assertVersionHigher('0.1.0', 'v0.2.0')).toThrow(/must be higher/);
		expect(() => assertVersionHigher('0.1.9', 'v0.2.0')).toThrow(/must be higher/);
	});
});

describe('release manifest and artifacts', () => {
	it('builds latest.json with darwin-aarch64 URL, exact signature text, notes, and date', () => {
		const dir = makeTempDir('wobble-release-manifest-');
		const sigPath = path.join(dir, 'Wobble.app.tar.gz.sig');
		writeFileSync(sigPath, '  synthetic-minisign-signature-payload  \n');

		const notes = buildReleaseNotes('First public release.');
		expect(notes).toContain('First public release.');
		expect(notes).toContain('System Settings > Privacy & Security > Open Anyway');

		const manifest = buildLatestJson({
			version: '0.1.0',
			notes,
			pubDate: '2026-12-29T00:00:00Z',
			repo: 'WobbleDev/wobble',
			tarballFilename: 'Wobble.app.tar.gz',
			signaturePath: sigPath
		});

		expect(manifest).toEqual({
			version: '0.1.0',
			notes,
			pub_date: '2026-12-29T00:00:00Z',
			platforms: {
				'darwin-aarch64': {
					signature: 'synthetic-minisign-signature-payload',
					url: 'https://github.com/WobbleDev/wobble/releases/download/v0.1.0/Wobble.app.tar.gz'
				}
			}
		});
	});

	it('fails when the signature, tarball, or dmg file is missing or empty', () => {
		const dir = makeTempDir('wobble-release-missing-');
		const dmgDir = path.join(dir, 'dmg');
		const macosDir = path.join(dir, 'macos');
		mkdirSync(dmgDir);
		mkdirSync(macosDir);

		expect(() => findReleaseArtifacts({ dmgDir, macosDir })).toThrow(/DMG installer/);

		writeFileSync(path.join(dmgDir, 'Wobble_0.1.0_aarch64.dmg'), 'dmg-bytes');
		expect(() => findReleaseArtifacts({ dmgDir, macosDir })).toThrow(/updater tarball/);

		writeFileSync(path.join(macosDir, 'Wobble.app.tar.gz'), 'tar-bytes');
		expect(() => findReleaseArtifacts({ dmgDir, macosDir })).toThrow(/updater signature/);

		writeFileSync(path.join(macosDir, 'Wobble.app.tar.gz.sig'), '');
		expect(() => findReleaseArtifacts({ dmgDir, macosDir })).toThrow(/missing or empty/);

		writeFileSync(path.join(macosDir, 'Wobble.app.tar.gz.sig'), 'sig-text');
		const found = findReleaseArtifacts({ dmgDir, macosDir });
		expect(found.dmg.filename).toBe('Wobble_0.1.0_aarch64.dmg');
		expect(found.tarball.filename).toBe('Wobble.app.tar.gz');
		expect(found.signature.filename).toBe('Wobble.app.tar.gz.sig');

		expect(() =>
			buildLatestJson({
				version: '0.1.0',
				notes: 'notes',
				pubDate: '2026-12-29T00:00:00Z',
				repo: 'WobbleDev/wobble',
				tarballFilename: 'Wobble.app.tar.gz',
				signaturePath: path.join(macosDir, 'does-not-exist.sig')
			})
		).toThrow(/Missing required release file/);
	});

	it('stamps the version into Cargo.toml, tauri.conf.json, and package.json', () => {
		const dir = makeTempDir('wobble-release-stamp-');
		mkdirSync(path.join(dir, 'src-tauri'));
		writeFileSync(
			path.join(dir, 'Cargo.toml'),
			'[workspace]\nmembers = ["src-tauri"]\n\n[workspace.package]\nversion = "0.0.1"\nedition = "2021"\n'
		);
		writeFileSync(
			path.join(dir, 'src-tauri', 'tauri.conf.json'),
			'{\n\t"productName": "Wobble",\n\t"version": "0.0.1"\n}\n'
		);
		writeFileSync(
			path.join(dir, 'package.json'),
			'{\n\t"name": "wobble",\n\t"version": "0.0.1"\n}\n'
		);

		stampVersionFiles(dir, '0.2.3');

		expect(readFileSync(path.join(dir, 'Cargo.toml'), 'utf8')).toContain('version = "0.2.3"');
		expect(
			JSON.parse(readFileSync(path.join(dir, 'src-tauri', 'tauri.conf.json'), 'utf8')).version
		).toBe('0.2.3');
		expect(JSON.parse(readFileSync(path.join(dir, 'package.json'), 'utf8')).version).toBe('0.2.3');
	});
});
