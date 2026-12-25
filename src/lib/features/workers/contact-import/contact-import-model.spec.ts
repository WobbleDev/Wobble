import { describe, expect, it, vi } from 'vitest';
import { ApiError } from '#lib/client/api-error.ts';
import {
	createContactImport,
	isMappingValid,
	mappedColumnCount,
	mappingsEqual,
	type ContactImportHost
} from './contact-import-model.svelte.ts';

function file(text: string, name = 'workers.csv') {
	const bytes = new TextEncoder().encode(text);
	return { name, arrayBuffer: async () => bytes.buffer };
}

const attribute = { id: 'a1', name: 'A1', kind: 'tag' as const, answers: [] };

function host(overrides: Partial<ContactImportHost> = {}): ContactImportHost {
	return {
		snapshot: vi.fn().mockResolvedValue({
			worksiteId: 'ws1',
			worksiteName: 'Worksite 01',
			attributes: [attribute],
			workers: []
		}),
		importRows: vi.fn().mockImplementation(async (rows: { row: number }[]) => ({
			imported: rows.length,
			created: rows.map((r) => ({ row: r.row, id: `w${r.row}` }))
		})),
		refresh: vi.fn().mockResolvedValue(undefined),
		openCreated: vi.fn().mockResolvedValue(undefined),
		...overrides
	};
}

const csv = 'Name,Phone\nWorker 01,5550100100\n,abc\nWorker 03,555-0101\n';

async function chooseAndReview(
	model: ReturnType<typeof createContactImport>,
	text = csv,
	name = 'workers.csv'
) {
	await model.chooseFile(file(text, name));
	expect(model.stage).toBe('mapping');
	expect(model.reviewRows()).toBe(true);
	expect(model.stage).toBe('review');
}

describe('the contact import', () => {
	it('opens Map columns after parsing the file and reading the Worksite snapshot', async () => {
		const model = createContactImport(host());
		await model.chooseFile(file(csv));
		expect(model.stage).toBe('mapping');
		expect(model.worksiteName).toBe('Worksite 01');
		expect(model.canReview).toBe(true);
		expect(model.draftSamples('name')).toEqual(['Worker 01', 'Worker 03']);
		expect(model.draftMappedCount).toBe(2);

		expect(model.reviewRows()).toBe(true);
		expect(model.stage).toBe('review');
		expect(model.skippedCount).toBe(1);
		expect(model.blankPhoneCount).toBe(1);
		expect(model.acceptedCount).toBe(2);
		expect(model.samples('name')).toEqual(['Worker 01', 'Worker 03']);
	});

	it('preserves the parsed file on Back from mapping and reopens it with Continue', async () => {
		const model = createContactImport(host());
		await model.chooseFile(file(csv, 'roster.csv'));
		model.setDraftColumn('phone', -1);

		model.back();
		expect(model.stage).toBe('upload');
		expect(model.hasFile).toBe(true);
		expect(model.fileName).toBe('roster.csv');

		model.continueToMapping();
		expect(model.stage).toBe('mapping');
		expect(model.draftMapping.columns.phone).toBe(-1);
		expect(model.canReview).toBe(true);
	});

	it('blocks Review when Name is missing or a reference is invalid', async () => {
		const model = createContactImport(host());
		await model.chooseFile(file(csv));
		model.setDraftColumn('name', -1);
		expect(model.canReview).toBe(false);
		expect(model.reviewRows()).toBe(false);
		expect(model.stage).toBe('mapping');

		model.setDraftColumn('name', 99);
		expect(model.canReview).toBe(false);
		expect(model.reviewRows()).toBe(false);

		model.setDraftColumn('name', 0);
		model.setDraftAttributeColumn('unknown-attr', 1);
		expect(model.canReview).toBe(false);
		expect(model.reviewRows()).toBe(false);

		model.setDraftAttributeColumn('unknown-attr', -1);
		expect(model.canReview).toBe(true);
		expect(model.reviewRows()).toBe(true);
	});

	it('preserves the prior draft when replacing with a file that fails to parse', async () => {
		const model = createContactImport(host());
		await chooseAndReview(model, csv, 'good.csv');
		expect(await model.chooseFile(file('Name,Phone\n', 'empty.csv'))).toBe(false);

		expect(model.error).toEqual({ code: 'empty' });
		expect(model.stage).toBe('review');
		expect(model.fileName).toBe('good.csv');
		expect(model.acceptedCount).toBe(2);
	});

	it('invalidates late file reads on replacement, reset, close, or Worksite change', async () => {
		let resolveFirst!: (value: ArrayBuffer) => void;
		const slowFile = {
			name: 'slow.csv',
			arrayBuffer: () =>
				new Promise<ArrayBuffer>((resolve) => {
					resolveFirst = resolve;
				})
		};
		const model = createContactImport(host());
		const pending = model.chooseFile(slowFile);
		expect(model.reading).toBe(true);

		model.cancelPendingRead();
		resolveFirst(new TextEncoder().encode(csv).buffer);
		expect(await pending).toBe(false);
		expect(model.stage).toBe('upload');
		expect(model.hasFile).toBe(false);
		expect(model.reading).toBe(false);

		// Worksite change resets an in-progress import.
		await model.chooseFile(file(csv));
		expect(model.stage).toBe('mapping');
		model.handleWorksiteChange('ws2');
		expect(model.stage).toBe('upload');
		expect(model.hasFile).toBe(false);
	});

	it('commits only accepted rows, with source rows and the reviewed vocabulary', async () => {
		const h = host();
		const model = createContactImport(h);
		await chooseAndReview(model);
		expect(await model.commit()).toBe(true);

		expect(h.importRows).toHaveBeenCalledWith(
			[
				{ row: 2, name: 'Worker 01', email: '', phone: '(555) 010-0100' },
				{ row: 4, name: 'Worker 03', email: '', phone: '' }
			],
			['a1']
		);
		expect(model.stage).toBe('complete');
		expect(model.committedBlankPhones).toBe(1);
		expect(model.committedSkipped).toBe(1);
		expect(h.refresh).toHaveBeenCalled();

		// No back navigation after a successful write.
		model.back();
		expect(model.stage).toBe('complete');
	});

	it('locks repeat submits and refuses commit outside Review', async () => {
		let resolveImport!: (value: {
			imported: number;
			created: { row: number; id: string }[];
		}) => void;
		const importRows = vi.fn().mockImplementation(
			() =>
				new Promise((resolve) => {
					resolveImport = resolve;
				})
		);
		const model = createContactImport(host({ importRows }));
		await model.chooseFile(file(csv));
		expect(await model.commit()).toBe(false);
		expect(importRows).not.toHaveBeenCalled();

		model.reviewRows();
		const first = model.commit();
		const second = model.commit();
		expect(await second).toBe(false);
		expect(importRows).toHaveBeenCalledTimes(1);

		resolveImport({
			imported: 2,
			created: [
				{ row: 2, id: 'w2' },
				{ row: 4, id: 'w4' }
			]
		});
		expect(await first).toBe(true);
		expect(model.stage).toBe('complete');
	});

	it('opens the created Workers in the reply order', async () => {
		const h = host();
		const model = createContactImport(h);
		await chooseAndReview(model);
		await model.commit();
		await model.continueToWorkers();
		expect(h.openCreated).toHaveBeenCalledWith('ws1', ['w2', 'w4']);
	});

	it('blocks the commit when the vocabulary changed after the review, then reads it again', async () => {
		const importRows = vi
			.fn()
			.mockRejectedValueOnce(
				new ApiError('Changed.', 'import_stale_vocabulary', {
					code: 'import_stale_vocabulary'
				})
			)
			.mockImplementation(async (rows: { row: number }[]) => ({
				imported: rows.length,
				created: rows.map((r) => ({ row: r.row, id: `w${r.row}` }))
			}));
		const snapshot = vi
			.fn()
			.mockResolvedValueOnce({
				worksiteId: 'ws1',
				worksiteName: 'Worksite 01',
				attributes: [attribute],
				workers: []
			})
			.mockResolvedValueOnce({
				worksiteId: 'ws1',
				worksiteName: 'Worksite 01',
				attributes: [attribute, { ...attribute, id: 'a2', name: 'A2' }],
				workers: []
			});
		const model = createContactImport(host({ importRows, snapshot }));
		await chooseAndReview(model);

		expect(await model.commit()).toBe(false);
		expect(model.error).toEqual({ code: 'stale_vocabulary' });
		expect(model.stage).toBe('review');
		expect(model.result).toBeNull();

		expect(await model.commit()).toBe(true);
		expect(importRows).toHaveBeenLastCalledWith(expect.anything(), ['a1', 'a2']);
	});

	it('invalidates a removed mapped Attribute choice and returns to Map columns', async () => {
		const importRows = vi.fn().mockRejectedValueOnce(
			new ApiError('Changed.', 'import_stale_vocabulary', {
				code: 'import_stale_vocabulary'
			})
		);
		const snapshot = vi
			.fn()
			.mockResolvedValueOnce({
				worksiteId: 'ws1',
				worksiteName: 'Worksite 01',
				attributes: [attribute],
				workers: []
			})
			.mockResolvedValueOnce({
				worksiteId: 'ws1',
				worksiteName: 'Worksite 01',
				attributes: [],
				workers: []
			});
		const model = createContactImport(host({ importRows, snapshot }));
		await chooseAndReview(model, 'Name,A1\nWorker 01,\n');
		expect(model.attributeColumns).toEqual({ a1: 1 });

		expect(await model.commit()).toBe(false);
		expect(model.error).toEqual({ code: 'stale_vocabulary' });
		expect(model.stage).toBe('mapping');
		expect(model.attributeColumns).toEqual({});
		expect(model.draftMapping.attributeColumns).toEqual({});
	});

	it('keeps the review and creates nothing when the commit fails', async () => {
		const h = host({ importRows: vi.fn().mockRejectedValue(new Error('down')) });
		const model = createContactImport(h);
		await chooseAndReview(model);
		expect(await model.commit()).toBe(false);
		expect(model.error).toEqual({ code: 'import_failed' });
		expect(model.stage).toBe('review');
	});

	it('reports a refresh failure without losing the result and retries refresh alone', async () => {
		const refresh = vi.fn().mockRejectedValueOnce(new Error('x')).mockResolvedValueOnce(undefined);
		const importRows = vi.fn().mockImplementation(async (rows: { row: number }[]) => ({
			imported: rows.length,
			created: rows.map((r) => ({ row: r.row, id: `w${r.row}` }))
		}));
		const model = createContactImport(host({ refresh, importRows }));
		await chooseAndReview(model);
		await model.commit();
		expect(model.stage).toBe('complete');
		expect(model.refreshFailed).toBe(true);
		expect(model.result?.created).toHaveLength(2);
		expect(importRows).toHaveBeenCalledTimes(1);

		expect(await model.retryRefresh()).toBe(true);
		expect(model.refreshFailed).toBe(false);
		expect(refresh).toHaveBeenCalledTimes(2);
		expect(importRows).toHaveBeenCalledTimes(1);
	});

	it('pages the problems view and resets to the first page on a filter change', async () => {
		const lines = Array.from({ length: 60 }, (_, i) => (i % 10 === 9 ? ',x' : `Worker ${i},`));
		const model = createContactImport(host());
		await chooseAndReview(model, `Name,Phone\n${lines.join('\n')}\n`);
		model.setPage(3);
		expect(model.view.page).toBe(3);
		model.setFilter('problems');
		expect(model.view.page).toBe(1);
		expect(model.view.total).toBe(6);
		model.setPage(9);
		expect(model.view.page).toBe(1);
	});

	it('stays on upload and says so for a file with no rows', async () => {
		const model = createContactImport(host());
		await model.chooseFile(file('Name,Phone\n'));
		expect(model.error).toEqual({ code: 'empty' });
		expect(model.stage).toBe('upload');
	});

	it('says whether a file is broken at a row, has no rows, or cannot be read at all', async () => {
		const model = createContactImport(host());
		expect(await model.chooseFile(file('Name\nAda\n"Grace'))).toBe(false);
		expect(model.error).toEqual({ code: 'parse', row: 3 });
		expect(await model.chooseFile(file('Name\n'))).toBe(false);
		expect(model.error).toEqual({ code: 'empty' });
		const arrayBuffer = () => Promise.reject(new Error('gone'));
		expect(await model.chooseFile({ name: 'gone.csv', arrayBuffer })).toBe(false);
		expect(model.error).toEqual({ code: 'read_failed' });
	});

	it('refuses a Windows-1252 file with accents and never imports replacement characters', async () => {
		const model = createContactImport(host());
		const csvText = 'Name,Email\nRené Example,rene@example.com\nSofía Example,sofia@example.com\n';
		const win1252Bytes = Uint8Array.from(csvText, (char) => char.charCodeAt(0));
		const win1252File = new File([win1252Bytes], 'workers.csv', { type: 'text/csv' });

		expect(await model.chooseFile(win1252File)).toBe(false);
		expect(model.error).toEqual({ code: 'not_utf8' });
		expect(model.stage).toBe('upload');
		expect(model.hasFile).toBe(false);
	});

	it('imports UTF-8 files with and without a byte order mark with accents intact', async () => {
		const csvText = 'Name,Email\nRené Example,rene@example.com\nSofía Example,sofia@example.com\n';
		const utf8Bytes = new TextEncoder().encode(csvText);
		const bomBytes = new Uint8Array([0xef, 0xbb, 0xbf, ...utf8Bytes]);

		for (const bytes of [utf8Bytes, bomBytes]) {
			const h = host();
			const model = createContactImport(h);
			const csvFile = new File([bytes], 'workers.csv', { type: 'text/csv' });

			expect(await model.chooseFile(csvFile)).toBe(true);
			expect(model.error).toBeNull();
			expect(model.stage).toBe('mapping');
			expect(model.headers).toEqual(['Name', 'Email']);
			expect(model.reviewRows()).toBe(true);
			expect(await model.commit()).toBe(true);
			expect(h.importRows).toHaveBeenCalledWith(
				[
					{ row: 2, name: 'René Example', email: 'rene@example.com', phone: '' },
					{ row: 3, name: 'Sofía Example', email: 'sofia@example.com', phone: '' }
				],
				['a1']
			);
		}
	});

	describe('mapping helpers', () => {
		it('counts distinct valid header indexes and compares normalized mappings in stable order', () => {
			const attrs = [
				{ id: 'b', name: 'B', kind: 'tag' as const, answers: [] },
				{ id: 'a', name: 'A', kind: 'tag' as const, answers: [] }
			];
			const first = {
				columns: { name: 0, phone: 1, email: -1 },
				attributeColumns: { b: 1, a: -1 }
			};
			const second = {
				columns: { name: 0, phone: 1, email: -1 },
				attributeColumns: { b: 1 }
			};
			expect(mappedColumnCount(first, 3)).toBe(2);
			expect(mappingsEqual(first, second, attrs)).toBe(true);
			expect(isMappingValid(first, 3, attrs)).toBe(true);
			expect(
				isMappingValid(
					{ columns: { name: 0, phone: -1, email: 3 }, attributeColumns: {} },
					3,
					attrs
				)
			).toBe(false);
		});
	});

	describe('Attributes and duplicates', () => {
		const department = {
			id: 'department',
			name: 'Department',
			kind: 'category' as const,
			answers: [
				{ id: 'kitchen', value: 'Kitchen' },
				{ id: 'cook', value: 'Cook', parentId: 'kitchen' },
				{ id: 'floor', value: 'Floor' }
			]
		};
		const skills = {
			id: 'skills',
			name: 'Skills',
			kind: 'tag' as const,
			answers: [
				{ id: 'spanish', value: 'Spanish' },
				{ id: 'forklift', value: 'Forklift' }
			]
		};
		const existing = [
			{ id: 'e1', name: 'Ada Lovelace', email: 'ada@example.test', phone: '(555) 010-0100' }
		];
		const withVocabulary = (overrides: Partial<ContactImportHost> = {}) =>
			host({
				snapshot: vi.fn().mockResolvedValue({
					worksiteId: 'ws1',
					worksiteName: 'Worksite 01',
					attributes: [department, skills],
					workers: existing
				}),
				...overrides
			});
		const attributeCsv =
			'Name,Department,Skills\n' +
			'Worker 01,Kitchen > Cook,Spanish; Forklift\n' +
			'Worker 02,Welding,Spanish\n' +
			'Worker 03,,Forklift\n';

		it('maps a column to an Attribute by its name and imports the chosen answers', async () => {
			const h = withVocabulary();
			const model = createContactImport(h);
			await chooseAndReview(model, attributeCsv);
			expect(model.attributeColumns).toEqual({ department: 1, skills: 2 });
			expect(model.undecidedCount).toBe(1);
			expect(await model.commit()).toBe(false);

			model.decideAttribute(3, 'omit');
			expect(await model.commit()).toBe(true);
			expect(h.importRows).toHaveBeenCalledWith(
				[
					{
						row: 2,
						name: 'Worker 01',
						email: '',
						phone: '',
						attributes: { department: 'cook', skills: ['spanish', 'forklift'] }
					},
					{ row: 3, name: 'Worker 02', email: '', phone: '', attributes: { skills: ['spanish'] } },
					{ row: 4, name: 'Worker 03', email: '', phone: '', attributes: { skills: ['forklift'] } }
				],
				['department', 'skills']
			);
		});

		it('isolates draft edits, restores exact state on Cancel/identical Apply, and confirms resets', async () => {
			const h = withVocabulary();
			const model = createContactImport(h);
			await chooseAndReview(model, attributeCsv);
			model.decideAttribute(3, 'omit');
			model.setFilter('problems');

			// Edit clone, verify live review is unchanged, then undo edit and apply.
			model.editMapping();
			expect(model.stage).toBe('mapping');
			model.setDraftAttributeColumn('skills', -1);
			expect(model.attributeColumns).toEqual({ department: 1, skills: 2 });
			expect(model.decisionRowCount).toBe(1);
			expect(model.undecidedCount).toBe(0);

			// Cancel restores exact filter and decisions.
			model.cancelMappingEdit();
			expect(model.stage).toBe('review');
			expect(model.filter).toBe('problems');
			expect(model.decisionRowCount).toBe(1);

			// Edit, undo back to identical map, Apply restores without prompt.
			model.editMapping();
			model.setDraftAttributeColumn('skills', -1);
			model.setDraftAttributeColumn('skills', 2);
			expect(model.reviewRows()).toBe(true);
			expect(model.pendingMappingReset).toBe(false);
			expect(model.filter).toBe('problems');
			expect(model.decisionRowCount).toBe(1);

			// Edit, Apply changed map with decisions prompts; Keep editing preserves live decisions.
			model.editMapping();
			model.setDraftAttributeColumn('skills', -1);
			expect(model.reviewRows()).toBe(false);
			expect(model.pendingMappingReset).toBe(true);
			model.cancelApplyMapping();
			expect(model.pendingMappingReset).toBe(false);
			expect(model.stage).toBe('mapping');
			expect(model.decisionRowCount).toBe(1);

			// Confirm swaps once, clears decisions, resets to All page 1.
			expect(model.reviewRows()).toBe(false);
			expect(model.confirmApplyMapping()).toBe(true);
			expect(model.stage).toBe('review');
			expect(model.filter).toBe('all');
			expect(model.view.page).toBe(1);
			expect(model.decisionRowCount).toBe(0);
			expect(model.attributeColumns).toEqual({ department: 1 });
			expect(model.undecidedCount).toBe(1);
		});

		it('confirms before replacing a file when decisions exist', async () => {
			const model = createContactImport(withVocabulary());
			await chooseAndReview(model, attributeCsv, 'first.csv');
			model.decideAttribute(3, 'omit');
			expect(model.decisionRowCount).toBe(1);

			expect(await model.chooseFile(file(csv, 'second.csv'))).toBe(false);
			expect(model.pendingReplace?.fileName).toBe('second.csv');
			expect(model.fileName).toBe('first.csv');
			expect(model.decisionRowCount).toBe(1);

			model.cancelReplaceFile();
			expect(model.pendingReplace).toBeNull();
			expect(model.fileName).toBe('first.csv');
			expect(model.decisionRowCount).toBe(1);

			expect(await model.chooseFile(file(csv, 'second.csv'))).toBe(false);
			model.confirmReplaceFile();
			expect(model.stage).toBe('mapping');
			expect(model.fileName).toBe('second.csv');
			expect(model.decisionRowCount).toBe(0);
		});

		it('skips a row the organizer skips, and creates no vocabulary for the unknown', async () => {
			const h = withVocabulary();
			const model = createContactImport(h);
			await chooseAndReview(model, attributeCsv);
			model.decideAttribute(3, 'skip');
			await model.commit();
			const sent = vi.mocked(h.importRows).mock.calls[0]?.[0] ?? [];
			expect(sent.map((row) => row.row)).toEqual([2, 4]);
			expect(model.committedSkipped).toBe(1);
		});

		it('keeps a row pending until it is decided, and decides all rows at once on request', async () => {
			const model = createContactImport(withVocabulary());
			await chooseAndReview(model, attributeCsv);
			expect(model.rows.map((row) => row.disposition)).toEqual(['import', 'undecided', 'import']);
			model.decideAllAttributes('omit');
			expect(model.undecidedCount).toBe(0);
		});

		it('asks again for every row after a different column is chosen', async () => {
			const model = createContactImport(withVocabulary());
			await chooseAndReview(model, attributeCsv);
			model.decideAttribute(3, 'omit');
			model.setAttributeColumn('skills', -1);
			expect(model.undecidedCount).toBe(1);
		});

		it('suggests existing Workers with their reasons and waits for Skip or create separate', async () => {
			const h = withVocabulary();
			const model = createContactImport(h);
			await chooseAndReview(model, 'Name,Phone,Email\nAda Lovelace,5550100100,\nWorker 02,,\n');
			const [first, second] = model.rows;
			expect(first?.duplicates).toEqual([
				{ workerId: 'e1', workerName: 'Ada Lovelace', reasons: ['phone', 'name'] }
			]);
			expect(second?.duplicates).toEqual([]);
			expect(first?.disposition).toBe('undecided');
			expect(await model.commit()).toBe(false);

			model.decideDuplicate(2, 'skip');
			expect(model.rows[0]?.disposition).toBe('skip');
			model.decideDuplicate(2, 'create');
			expect(model.rows[0]?.disposition).toBe('import');
		});

		it('never merges: creating separately offers the pair to compare by hand', async () => {
			const h = withVocabulary();
			const model = createContactImport(h);
			await chooseAndReview(model, 'Name,Phone\nAda Lovelace,5550100100\nWorker 02,\n');
			model.decideDuplicate(2, 'create');
			await model.commit();
			expect(model.committedDuplicateCount).toBe(1);
			await model.continueToDuplicates();
			expect(h.openCreated).toHaveBeenCalledWith('ws1', ['w2', 'e1']);
		});

		it('blocks the commit when an answer was removed between review and commit, then asks again', async () => {
			const importRows = vi.fn().mockRejectedValueOnce(
				new ApiError('Changed.', 'import_stale_vocabulary', {
					code: 'import_stale_vocabulary'
				})
			);
			const snapshot = vi
				.fn()
				.mockResolvedValueOnce({
					worksiteId: 'ws1',
					worksiteName: 'Worksite 01',
					attributes: [department, skills],
					workers: []
				})
				.mockResolvedValueOnce({
					worksiteId: 'ws1',
					worksiteName: 'Worksite 01',
					attributes: [department, { ...skills, answers: [skills.answers[1]!] }],
					workers: []
				});
			const model = createContactImport(host({ importRows, snapshot }));
			await chooseAndReview(model, attributeCsv);
			model.decideAttribute(3, 'omit');

			expect(await model.commit()).toBe(false);
			expect(model.error).toEqual({ code: 'stale_vocabulary' });
			expect(model.result).toBeNull();
			// "Spanish" no longer exists: its rows are put to the organizer again.
			expect(model.undecidedCount).toBe(2);
		});

		it('matches a text Attribute column by name, imports its text, and holds over-long cells for review', async () => {
			const nickname = { id: 'nickname', name: 'Nickname', kind: 'text' as const, answers: [] };
			const h = host({
				snapshot: vi.fn().mockResolvedValue({
					worksiteId: 'ws1',
					worksiteName: 'Worksite 01',
					attributes: [nickname],
					workers: []
				})
			});
			const model = createContactImport(h);
			const overLong = 'x'.repeat(201);
			const textCsv =
				'Name,Nickname\n' +
				'Worker 01,"Café, ""el jefe""\nline 2"\n' +
				`Worker 02,${overLong}\n` +
				'Worker 03,\n';

			await chooseAndReview(model, textCsv);
			expect(model.attributeColumns).toEqual({ nickname: 1 });
			expect(model.undecidedCount).toBe(1);
			expect(await model.commit()).toBe(false);

			model.decideAttribute(3, 'omit');
			expect(await model.commit()).toBe(true);
			expect(h.importRows).toHaveBeenCalledWith(
				[
					{
						row: 2,
						name: 'Worker 01',
						email: '',
						phone: '',
						attributes: { nickname: 'Café, "el jefe" line 2' }
					},
					{ row: 3, name: 'Worker 02', email: '', phone: '' },
					{ row: 4, name: 'Worker 03', email: '', phone: '' }
				],
				['nickname']
			);
		});
	});
});
