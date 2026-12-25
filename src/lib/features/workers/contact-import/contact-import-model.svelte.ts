/**
 * The CSV import's behaviour, apart from the dialog that shows it: reading the file,
 * the column mapping, the review view (filter and page), the commit and what follows it.
 * The host is the boundary: the live Worksite and Attribute snapshot, the commit, the
 * list refresh and the hand-off to the created Workers.
 */
import { SvelteMap, SvelteSet } from 'svelte/reactivity';
import { ApiError } from '#lib/client/api-error.ts';
import type { ImportReply } from '#lib/client/generated/ImportReply.ts';
import type { ImportWorkerRow } from '#lib/client/generated/ImportWorkerRow.ts';
import type { WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import {
	acceptedRows,
	mappingSamples,
	reviewPage,
	reviewRows,
	type AttributeDecision,
	type DuplicateDecision,
	type ReviewFilter,
	type RowDecisions
} from './csv-import-review.ts';
import type { ExistingContact } from './duplicate-signals.ts';
import {
	ContactCsvError,
	decodeUtf8Csv,
	mapContactCsvRow,
	parseContactCsv,
	type ContactCsvColumns
} from './csv-import-utils.ts';

export type ImportSnapshot = {
	worksiteId: string | null;
	worksiteName: string;
	/** The Attribute definitions the review is read against. */
	attributes: WorkerAttributeDefinition[];
	/** The Workers already in the Worksite, for duplicate suggestions. */
	workers: ExistingContact[];
};

export type ContactImportHost = {
	snapshot(): Promise<ImportSnapshot>;
	importRows(rows: ImportWorkerRow[], attributeIds: string[]): Promise<ImportReply>;
	refresh(): Promise<void>;
	openCreated(worksiteId: string | null, ids: string[]): Promise<void> | void;
};

export type ImportStage = 'upload' | 'mapping' | 'review' | 'complete';

/** A column mapping pairing contact roles and Attribute ids to CSV header indexes. */
export type ColumnMapping = {
	columns: ContactCsvColumns;
	attributeColumns: Record<string, number>;
};

export type PendingFileReplacement = {
	fileName: string;
	headers: string[];
	rows: string[][];
	suggestedColumns: ContactCsvColumns;
	snapshot: ImportSnapshot;
};

/** What went wrong, for the dialog to word. */
export type ImportError =
	| { code: 'parse'; row: number }
	| { code: 'empty' | 'not_utf8' | 'read_failed' | 'import_failed' | 'stale_vocabulary' };

export type ContactImportFile = { name: string; arrayBuffer(): Promise<ArrayBuffer> };

function isValidHeaderIndex(index: number | undefined, headerCount: number): boolean {
	return index !== undefined && Number.isInteger(index) && index >= 0 && index < headerCount;
}

function normalizeColumnIndex(index: number | undefined): number {
	return index === undefined || index < 0 ? -1 : index;
}

/** Deep copy of a column mapping so draft edits never touch the live review. */
export function cloneMapping(mapping: ColumnMapping): ColumnMapping {
	return {
		columns: { ...mapping.columns },
		attributeColumns: { ...mapping.attributeColumns }
	};
}

/**
 * Checks that Name maps to a valid header index and every chosen optional or Attribute
 * reference points to an existing header and Attribute id.
 */
export function isMappingValid(
	mapping: ColumnMapping,
	headerCount: number,
	attributes: readonly WorkerAttributeDefinition[]
): boolean {
	if (!isValidHeaderIndex(mapping.columns.name, headerCount)) return false;
	for (const role of ['email', 'phone'] as const) {
		const index = mapping.columns[role];
		if (index !== -1 && !isValidHeaderIndex(index, headerCount)) return false;
	}
	const validIds = new SvelteSet(attributes.map((attribute) => attribute.id));
	for (const [attributeId, index] of Object.entries(mapping.attributeColumns)) {
		if (index === undefined || index === -1) continue;
		if (!validIds.has(attributeId) || !isValidHeaderIndex(index, headerCount)) return false;
	}
	return true;
}

/**
 * Compares Name, Email, Phone, and Attribute ID to source index pairs in stable order,
 * normalizing unmapped values to -1.
 */
export function mappingsEqual(
	a: ColumnMapping,
	b: ColumnMapping,
	attributes: readonly WorkerAttributeDefinition[]
): boolean {
	if (
		normalizeColumnIndex(a.columns.name) !== normalizeColumnIndex(b.columns.name) ||
		normalizeColumnIndex(a.columns.email) !== normalizeColumnIndex(b.columns.email) ||
		normalizeColumnIndex(a.columns.phone) !== normalizeColumnIndex(b.columns.phone)
	) {
		return false;
	}
	const ids = Array.from(
		new SvelteSet([
			...attributes.map((attribute) => attribute.id),
			...Object.keys(a.attributeColumns),
			...Object.keys(b.attributeColumns)
		])
	).sort();
	for (const id of ids) {
		if (
			normalizeColumnIndex(a.attributeColumns[id]) !== normalizeColumnIndex(b.attributeColumns[id])
		) {
			return false;
		}
	}
	return true;
}

/** Counts distinct valid CSV source column indexes referenced by a mapping. */
export function mappedColumnCount(mapping: ColumnMapping, headerCount: number): number {
	const distinct = new SvelteSet<number>();
	for (const index of [
		mapping.columns.name,
		mapping.columns.email,
		mapping.columns.phone,
		...Object.values(mapping.attributeColumns)
	]) {
		if (isValidHeaderIndex(index, headerCount)) distinct.add(index);
	}
	return distinct.size;
}

/** Strips Attribute column choices that no longer exist in the vocabulary or headers. */
function pruneInvalidAttributeColumns(
	current: Readonly<Record<string, number>>,
	attributes: readonly WorkerAttributeDefinition[],
	headerCount: number
): { next: Record<string, number>; removed: boolean } {
	const validIds = new SvelteSet(attributes.map((attribute) => attribute.id));
	const next: Record<string, number> = {};
	let removed = false;
	for (const [id, index] of Object.entries(current)) {
		if (index === undefined || index < 0) continue;
		if (!validIds.has(id) || !isValidHeaderIndex(index, headerCount)) {
			removed = true;
			continue;
		}
		next[id] = index;
	}
	return { next, removed };
}

export function createContactImport(host: ContactImportHost) {
	let stage = $state<ImportStage>('upload');
	let fileName = $state('');
	let headers = $state<string[]>([]);
	let csvRows = $state.raw<string[][]>([]);
	let columns = $state<ContactCsvColumns>({ name: -1, email: -1, phone: -1 });
	let snapshot = $state.raw<ImportSnapshot>({
		worksiteId: null,
		worksiteName: '',
		attributes: [],
		workers: []
	});
	/** The CSV column read for each Attribute, by Attribute id. */
	let attributeColumns = $state<Record<string, number>>({});
	/** Separate clone edited on the Map columns step without mutating the live review. */
	let draftMapping = $state<ColumnMapping | null>(null);
	/** Where the current mapping edit began, so Cancel/identical Apply knows what to restore. */
	let draftSource = $state<'upload' | 'review'>('upload');
	/** Saved review filter/page while revising the mapping. */
	let savedReview = $state<{ filter: ReviewFilter; pageNumber: number } | null>(null);
	/** Pending file waiting for confirmation before replacing a draft with decisions. */
	let pendingReplace = $state.raw<PendingFileReplacement | null>(null);
	/** True when Apply mapping changed the map while decisions exist and waits for confirmation. */
	let pendingMappingReset = $state(false);
	/** What the organizer decided for each row that asked, by source row. */
	const decisions = new SvelteMap<number, RowDecisions>();
	let filter = $state<ReviewFilter>('all');
	let pageNumber = $state(1);
	let reading = $state(false);
	let importing = $state(false);
	let refreshing = $state(false);
	let error = $state<ImportError | null>(null);
	let refreshFailed = $state(false);
	let result = $state<ImportReply | null>(null);
	/** The rows the commit carried, kept so the completion can state what it did. */
	let committedBlankPhones = $state(0);
	let committedSkipped = $state(0);
	/** Rows imported next to Workers they may duplicate: the created id and the Workers it may be. */
	let committedDuplicates = $state.raw<{ created: string; candidates: string[] }[]>([]);
	/** Monotonic counter invalidating stale file reads on replacement, reset, close or Worksite change. */
	let readGeneration = 0;

	const attributeIds = $derived(snapshot.attributes.map((attribute) => attribute.id));
	const hasFile = $derived(headers.length > 0 && csvRows.length > 0);
	const decisionRowCount = $derived(decisions.size);
	const activeDraftMapping = $derived<ColumnMapping>(draftMapping ?? { columns, attributeColumns });
	const canReview = $derived(
		hasFile && isMappingValid(activeDraftMapping, headers.length, snapshot.attributes)
	);
	const mappedCount = $derived(mappedColumnCount({ columns, attributeColumns }, headers.length));
	const draftMappedCount = $derived(mappedColumnCount(activeDraftMapping, headers.length));
	const rows = $derived(
		columns.name < 0
			? []
			: reviewRows(
					csvRows.map((row, index) => mapContactCsvRow(row, index, columns)),
					{
						attributes: snapshot.attributes,
						attributeColumns,
						csvRows,
						existing: snapshot.workers,
						decisions
					}
				)
	);
	const accepted = $derived(acceptedRows(rows, snapshot.attributes));
	const undecidedCount = $derived(rows.filter((row) => row.disposition === 'undecided').length);
	const blankPhoneCount = $derived(rows.filter((row) => row.disposition === 'blank-phone').length);
	const skippedCount = $derived(rows.filter((row) => row.disposition === 'skip').length);
	const problemRowCount = $derived(rows.filter((row) => row.problems.length > 0).length);
	const view = $derived(reviewPage(rows, filter, pageNumber));

	function cancelPendingRead() {
		readGeneration += 1;
		reading = false;
	}

	function reset() {
		readGeneration += 1;
		stage = 'upload';
		fileName = '';
		headers = [];
		csvRows = [];
		columns = { name: -1, email: -1, phone: -1 };
		attributeColumns = {};
		draftMapping = null;
		draftSource = 'upload';
		savedReview = null;
		pendingReplace = null;
		pendingMappingReset = false;
		filter = 'all';
		pageNumber = 1;
		reading = false;
		importing = false;
		refreshing = false;
		error = null;
		refreshFailed = false;
		result = null;
		committedBlankPhones = 0;
		committedSkipped = 0;
		committedDuplicates = [];
		decisions.clear();
	}

	/** Invalidates any in-flight read and resets if the active Worksite changed. */
	function handleWorksiteChange(worksiteId: string | null) {
		if (snapshot.worksiteId !== null && worksiteId !== snapshot.worksiteId) {
			reset();
		}
	}

	/** The Attribute whose name a header matches, for headers nothing else claimed. */
	function suggestAttributeColumns(
		headerRow: readonly string[],
		taken: ContactCsvColumns,
		attributes: readonly WorkerAttributeDefinition[]
	) {
		const claimed = [taken.name, taken.email, taken.phone];
		const suggested: Record<string, number> = {};
		const normal = (text: string) => text.normalize('NFC').trim().toLocaleLowerCase();
		for (const attribute of attributes) {
			const index = headerRow.findIndex(
				(header, at) => !claimed.includes(at) && normal(header) === normal(attribute.name)
			);
			if (index >= 0) {
				suggested[attribute.id] = index;
				claimed.push(index);
			}
		}
		return suggested;
	}

	function applyParsedFile(next: PendingFileReplacement) {
		snapshot = next.snapshot;
		fileName = next.fileName;
		headers = next.headers;
		csvRows = next.rows;
		const suggested: ColumnMapping = {
			columns: { ...next.suggestedColumns },
			attributeColumns: suggestAttributeColumns(
				next.headers,
				next.suggestedColumns,
				next.snapshot.attributes
			)
		};
		columns = { ...suggested.columns };
		attributeColumns = { ...suggested.attributeColumns };
		draftMapping = cloneMapping(suggested);
		draftSource = 'upload';
		savedReview = null;
		pendingReplace = null;
		pendingMappingReset = false;
		decisions.clear();
		filter = 'all';
		pageNumber = 1;
		error = null;
		stage = 'mapping';
	}

	async function chooseFile(file: ContactImportFile): Promise<boolean> {
		const token = ++readGeneration;
		reading = true;
		error = null;
		try {
			const text = decodeUtf8Csv(await file.arrayBuffer());
			if (token !== readGeneration) return false;
			const parsed = await parseContactCsv(text);
			if (token !== readGeneration) return false;
			// The vocabulary the review is read against, taken with the file.
			const nextSnapshot = await host.snapshot();
			if (token !== readGeneration) return false;
			const payload: PendingFileReplacement = {
				fileName: file.name,
				headers: parsed.headers,
				rows: parsed.rows,
				suggestedColumns: parsed.suggestedColumns,
				snapshot: nextSnapshot
			};
			if (decisions.size > 0) {
				pendingReplace = payload;
				return false;
			}
			applyParsedFile(payload);
			return true;
		} catch (cause) {
			if (token !== readGeneration) return false;
			error =
				cause instanceof ContactCsvError && cause.code === 'parse'
					? { code: 'parse', row: cause.row ?? 1 }
					: cause instanceof ContactCsvError && cause.code === 'not_utf8'
						? { code: 'not_utf8' }
						: cause instanceof ContactCsvError
							? { code: 'empty' }
							: { code: 'read_failed' };
			return false;
		} finally {
			if (token === readGeneration) reading = false;
		}
	}

	function confirmReplaceFile() {
		if (!pendingReplace) return;
		applyParsedFile(pendingReplace);
	}

	function cancelReplaceFile() {
		pendingReplace = null;
	}

	function continueToMapping() {
		if (!hasFile) return;
		if (!draftMapping) {
			draftMapping = cloneMapping({ columns, attributeColumns });
		}
		error = null;
		stage = 'mapping';
	}

	/** Opens a separate draft clone to revise the mapping from Review. */
	function editMapping() {
		if (stage !== 'review' && stage !== 'mapping') return;
		if (stage === 'review') {
			savedReview = { filter, pageNumber };
			draftSource = 'review';
		}
		draftMapping = cloneMapping({ columns, attributeColumns });
		pendingMappingReset = false;
		error = null;
		stage = 'mapping';
	}

	/** Cancels editing the mapping clone and restores the live review untouched. */
	function cancelMappingEdit() {
		draftMapping = null;
		pendingMappingReset = false;
		if (savedReview) {
			filter = savedReview.filter;
			pageNumber = savedReview.pageNumber;
			savedReview = null;
		}
		draftSource = 'upload';
		stage = 'review';
	}

	function setDraftColumn(role: keyof ContactCsvColumns, index: number) {
		const base = draftMapping ?? cloneMapping({ columns, attributeColumns });
		draftMapping = {
			columns: { ...base.columns, [role]: index },
			attributeColumns: { ...base.attributeColumns }
		};
	}

	function setDraftAttributeColumn(attributeId: string, index: number) {
		const base = draftMapping ?? cloneMapping({ columns, attributeColumns });
		const nextAttributes = { ...base.attributeColumns };
		if (index < 0) {
			delete nextAttributes[attributeId];
		} else {
			nextAttributes[attributeId] = index;
		}
		draftMapping = {
			columns: { ...base.columns },
			attributeColumns: nextAttributes
		};
	}

	// On the mapping step edits go to the draft clone; outside it (direct model calls)
	// changing the live mapping clears decisions so they never describe different cells.
	function setColumn(role: keyof ContactCsvColumns, index: number) {
		if (stage === 'mapping') {
			setDraftColumn(role, index);
			return;
		}
		columns = { ...columns, [role]: index };
		decisions.clear();
		pageNumber = 1;
	}

	function setAttributeColumn(attributeId: string, index: number) {
		if (stage === 'mapping') {
			setDraftAttributeColumn(attributeId, index);
			return;
		}
		const nextAttributes = { ...attributeColumns };
		if (index < 0) {
			delete nextAttributes[attributeId];
		} else {
			nextAttributes[attributeId] = index;
		}
		attributeColumns = nextAttributes;
		decisions.clear();
		pageNumber = 1;
	}

	function commitDraftMapping(next: ColumnMapping, clearDecisions: boolean) {
		columns = { ...next.columns };
		attributeColumns = { ...next.attributeColumns };
		if (clearDecisions) {
			decisions.clear();
			filter = 'all';
			pageNumber = 1;
		} else if (savedReview) {
			filter = savedReview.filter;
			pageNumber = savedReview.pageNumber;
		}
		draftMapping = null;
		savedReview = null;
		pendingMappingReset = false;
		draftSource = 'upload';
		error = null;
		stage = 'review';
	}

	/**
	 * Applies the draft mapping and enters Review.
	 * Returns true when Review opens immediately, false when blocked by invalid references
	 * or waiting for confirmation to reset existing decisions.
	 */
	function reviewRowsAction(): boolean {
		if (!hasFile) return false;
		const candidate = draftMapping ?? cloneMapping({ columns, attributeColumns });
		if (!isMappingValid(candidate, headers.length, snapshot.attributes)) return false;

		const changed = !mappingsEqual(candidate, { columns, attributeColumns }, snapshot.attributes);
		if (!changed) {
			commitDraftMapping(candidate, false);
			return true;
		}
		if (decisions.size > 0) {
			pendingMappingReset = true;
			return false;
		}
		commitDraftMapping(candidate, true);
		return true;
	}

	function confirmApplyMapping(): boolean {
		const candidate = draftMapping;
		if (!candidate || !isMappingValid(candidate, headers.length, snapshot.attributes)) {
			pendingMappingReset = false;
			return false;
		}
		commitDraftMapping(candidate, true);
		return true;
	}

	function cancelApplyMapping() {
		pendingMappingReset = false;
	}

	function decide(row: number, change: RowDecisions) {
		decisions.set(row, { ...decisions.get(row), ...change });
	}

	function decideAttribute(row: number, decision: AttributeDecision) {
		decide(row, { attribute: decision });
	}

	function decideDuplicate(row: number, decision: DuplicateDecision) {
		decide(row, { duplicate: decision });
	}

	/** The organizer's one answer for every row still waiting on it. */
	function decideAllAttributes(decision: AttributeDecision) {
		for (const row of rows) {
			if (
				row.valid &&
				row.decisions.attribute === undefined &&
				row.attributes.some((entry) => entry.reading.problems.length > 0)
			) {
				decideAttribute(row.rowNumber, decision);
			}
		}
	}

	function decideAllDuplicates(decision: DuplicateDecision) {
		for (const row of rows) {
			if (row.duplicates.length > 0 && row.decisions.duplicate === undefined) {
				decideDuplicate(row.rowNumber, decision);
			}
		}
	}

	function setFilter(next: ReviewFilter) {
		filter = next;
		pageNumber = 1;
	}

	function setPage(next: number) {
		pageNumber = reviewPage(rows, filter, next).page;
	}

	function back() {
		error = null;
		if (stage === 'review') {
			editMapping();
		} else if (stage === 'mapping') {
			pendingMappingReset = false;
			stage = 'upload';
		}
	}

	/** Commits the accepted rows. Answers whether Workers were created. */
	async function commit(): Promise<boolean> {
		if (stage !== 'review' || importing || accepted.length === 0 || undecidedCount > 0) {
			return false;
		}
		importing = true;
		error = null;
		refreshFailed = false;
		try {
			result = await host.importRows(accepted, attributeIds);
		} catch (cause) {
			if (cause instanceof ApiError && cause.code === 'import_stale_vocabulary') {
				// Nothing was created. Read the vocabulary again so the next Import commits
				// against what the Worksite holds now.
				error = { code: 'stale_vocabulary' };
				// What was decided described the old vocabulary, so it is asked again.
				decisions.clear();
				try {
					const nextSnapshot = await host.snapshot();
					snapshot = nextSnapshot;
					const pruned = pruneInvalidAttributeColumns(
						attributeColumns,
						nextSnapshot.attributes,
						headers.length
					);
					if (pruned.removed) {
						attributeColumns = pruned.next;
						draftMapping = cloneMapping({ columns, attributeColumns: pruned.next });
						draftSource = 'upload';
						savedReview = null;
						filter = 'all';
						pageNumber = 1;
						stage = 'mapping';
					}
				} catch {
					// The next commit is refused the same way until the snapshot reads.
				}
			} else {
				error = { code: 'import_failed' };
			}
			return false;
		} finally {
			importing = false;
		}
		committedBlankPhones = blankPhoneCount;
		committedSkipped = skippedCount;
		const createdRows = result.created;
		committedDuplicates = rows.flatMap((row) => {
			const created = createdRows.find((entry) => entry.row === row.rowNumber)?.id;
			return created !== undefined && row.duplicates.length > 0
				? [{ created, candidates: row.duplicates.map((duplicate) => duplicate.workerId) }]
				: [];
		});
		stage = 'complete';
		await retryRefresh();
		return true;
	}

	/** Retries refreshing the Worksite view after a successful import without re-importing. */
	async function retryRefresh(): Promise<boolean> {
		if (stage !== 'complete' || refreshing) return false;
		refreshing = true;
		try {
			await host.refresh();
			refreshFailed = false;
			return true;
		} catch {
			refreshFailed = true;
			return false;
		} finally {
			refreshing = false;
		}
	}

	/** Opens the created Workers, in the order the file listed them. */
	async function continueToWorkers() {
		if (!result || result.created.length === 0) return;
		await host.openCreated(
			snapshot.worksiteId,
			result.created.map((created) => created.id)
		);
	}

	/**
	 * Opens each Worker created beside the ones it may duplicate, in file order, so the
	 * organizer can compare them and merge by hand. Nothing is merged here.
	 */
	async function continueToDuplicates() {
		if (committedDuplicates.length === 0) return;
		const ids = committedDuplicates
			.flatMap((entry) => [entry.created, ...entry.candidates])
			.filter((id, at, all) => all.indexOf(id) === at);
		await host.openCreated(snapshot.worksiteId, ids);
	}

	return {
		reset,
		cancelPendingRead,
		handleWorksiteChange,
		confirmReplaceFile,
		cancelReplaceFile,
		continueToMapping,
		editMapping,
		cancelMappingEdit,
		setDraftColumn,
		setDraftAttributeColumn,
		reviewRows: reviewRowsAction,
		confirmApplyMapping,
		cancelApplyMapping,
		setAttributeColumn,
		decideAttribute,
		decideDuplicate,
		decideAllAttributes,
		decideAllDuplicates,
		continueToDuplicates,
		chooseFile,
		setColumn,
		setFilter,
		setPage,
		back,
		commit,
		retryRefresh,
		continueToWorkers,
		get stage() {
			return stage;
		},
		get hasFile() {
			return hasFile;
		},
		get canReview() {
			return canReview;
		},
		get draftSource() {
			return draftSource;
		},
		get draftMapping() {
			return activeDraftMapping;
		},
		get draftMappedCount() {
			return draftMappedCount;
		},
		get mappedCount() {
			return mappedCount;
		},
		get decisionRowCount() {
			return decisionRowCount;
		},
		get pendingReplace() {
			return pendingReplace;
		},
		get pendingMappingReset() {
			return pendingMappingReset;
		},
		get fileName() {
			return fileName;
		},
		get headers() {
			return headers;
		},
		get columns() {
			return columns;
		},
		get attributes() {
			return snapshot.attributes;
		},
		get attributeColumns() {
			return attributeColumns;
		},
		get undecidedCount() {
			return undecidedCount;
		},
		get committedDuplicateCount() {
			return committedDuplicates.length;
		},
		attributeSamples(attributeId: string) {
			return mappingSamples(csvRows, attributeColumns[attributeId] ?? -1);
		},
		draftAttributeSamples(attributeId: string) {
			return mappingSamples(csvRows, activeDraftMapping.attributeColumns[attributeId] ?? -1);
		},
		draftSamples(role: keyof ContactCsvColumns) {
			return mappingSamples(csvRows, activeDraftMapping.columns[role]);
		},
		get csvRows() {
			return csvRows;
		},
		get worksiteName() {
			return snapshot.worksiteName;
		},
		get filter() {
			return filter;
		},
		get view() {
			return view;
		},
		get rows() {
			return rows;
		},
		get acceptedCount() {
			return accepted.length;
		},
		get skippedCount() {
			return skippedCount;
		},
		get blankPhoneCount() {
			return blankPhoneCount;
		},
		get problemRowCount() {
			return problemRowCount;
		},
		get reading() {
			return reading;
		},
		get importing() {
			return importing;
		},
		get refreshing() {
			return refreshing;
		},
		get error() {
			return error;
		},
		get refreshFailed() {
			return refreshFailed;
		},
		get result() {
			return result;
		},
		get committedBlankPhones() {
			return committedBlankPhones;
		},
		get committedSkipped() {
			return committedSkipped;
		},
		samples(role: keyof ContactCsvColumns) {
			return mappingSamples(csvRows, columns[role]);
		}
	};
}
