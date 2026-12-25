// Local Markdown only. Never descend into a worktree, a backup or an inbox.
import { lstatSync, mkdirSync, readdirSync, realpathSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const day = 86_400_000;
const retention = { archive: 14, overnight: 30 } as const;

function directory(path: string, create = false) {
	const stat = lstatSync(path, { throwIfNoEntry: false });
	if (stat?.isDirectory()) return true;
	if (stat) throw new Error(`Expected a real directory at ${path}`);
	if (create) mkdirSync(path, { mode: 0o700 });
	return create;
}

function reportDate(name: string) {
	const date = /^(\d{4}-\d{2}-\d{2})\.md$/.exec(name)?.[1];
	if (!date) return;
	const value = Date.parse(date);
	if (Number.isFinite(value) && new Date(value).toISOString().slice(0, 10) === date) return value;
}

export function cleanScratch(
	root: string,
	mode: '--init' | '--dry-run' | '--apply',
	now = Date.now()
) {
	const scratch = join(root, '.scratch');
	const init = mode === '--init';
	if (!directory(scratch, init)) return [];
	if (init) {
		for (const folder of ['inbox', 'active', 'preserved', ...Object.keys(retention)]) {
			directory(join(scratch, folder), true);
		}
		return [];
	}

	const folders = (['archive', 'overnight'] as const).filter((folder) =>
		directory(join(scratch, folder))
	);
	const files: string[] = [];
	for (const folder of folders) {
		const cutoff = now - retention[folder] * day;
		for (const name of readdirSync(join(scratch, folder)).sort()) {
			if (name.startsWith('.') || !name.endsWith('.md')) continue;
			if (folder === 'overnight' && (reportDate(name) ?? Infinity) > cutoff) continue;
			const path = join(scratch, folder, name);
			const file = lstatSync(path, { throwIfNoEntry: false });
			if (!file?.isFile() || file.nlink !== 1) continue;
			// Moving an old draft into the archive can preserve mtime. Give it a full
			// retention period after its latest rename, copy or content change.
			if (Math.max(file.ctimeMs, file.birthtimeMs, file.mtimeMs) > cutoff) continue;
			if (mode === '--apply') unlinkSync(path);
			files.push(join('.scratch', folder, name));
		}
	}
	return files;
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
	const [mode = '--dry-run', ...extra] = process.argv.slice(2);
	if (extra.length || (mode !== '--dry-run' && mode !== '--apply' && mode !== '--init')) {
		console.error('Usage: npm run scratch:clean -- [--dry-run | --apply | --init]');
		process.exit(2);
	}
	const files = cleanScratch(fileURLToPath(new URL('../', import.meta.url)), mode);
	if (mode === '--init') {
		console.log('Local scratch folders ready.');
	} else {
		for (const file of files) console.log(JSON.stringify(file));
		console.log(
			`${mode === '--apply' ? 'Removed' : 'Dry run, would remove'} ${files.length} documents.`
		);
	}
}
