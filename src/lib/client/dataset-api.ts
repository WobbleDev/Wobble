/**
 * The worksite snapshot the shell loads: the seven fields `+layout.server.ts`
 * used to assemble, fetched as one reply and decoded before anything trusts it.
 */
import type { DatasetReply } from '#lib/client/generated/DatasetReply.ts';
import type { WorksiteDataset } from '#lib/shared/app/worksite-dataset.ts';
import type {
	Agitation,
	AttributeAnswer,
	Language,
	Worker,
	WorkerAttributeDefinition,
	Worksite
} from '#lib/domain-vocabulary.ts';
import { isAppSettings } from '#lib/shared/app/app-settings.ts';
import {
	isAbbreviation,
	isAbbreviationOrigin,
	type AbbreviationOrigin
} from '#lib/shared/text/abbreviation.ts';
import { isRecord } from './api-decode.ts';
import { readStoredActiveWorksiteId } from './active-worksite-storage.ts';
import { activeWorksiteHeaderName, requestJson } from './request-json.ts';

function decodeAnswers(value: unknown): AttributeAnswer[] {
	if (!Array.isArray(value)) throw new Error('Server returned an invalid attribute.');

	return value.map((answer) => {
		if (
			!isRecord(answer) ||
			typeof answer.id !== 'string' ||
			answer.id.length === 0 ||
			typeof answer.value !== 'string'
		) {
			throw new Error('Server returned an invalid attribute.');
		}

		if (
			answer.parentId !== undefined &&
			(typeof answer.parentId !== 'string' || answer.parentId.length === 0)
		) {
			throw new Error('Server returned an invalid attribute.');
		}

		if (answer.mode !== undefined && answer.mode !== 'single' && answer.mode !== 'multi') {
			throw new Error('Server returned an invalid attribute.');
		}

		// A Abbreviation travels with its origin, and the core never sends an over-long one.
		const hasForm = answer.abbreviation !== undefined;
		if (
			hasForm !== (answer.abbreviationOrigin !== undefined) ||
			(hasForm &&
				(!isAbbreviation(answer.abbreviation) || !isAbbreviationOrigin(answer.abbreviationOrigin)))
		) {
			throw new Error('Server returned an invalid attribute.');
		}

		return {
			id: answer.id,
			value: answer.value,
			...(answer.parentId === undefined ? {} : { parentId: answer.parentId }),
			...(answer.mode === undefined ? {} : { mode: answer.mode }),
			...(hasForm
				? {
						abbreviation: answer.abbreviation as string,
						abbreviationOrigin: answer.abbreviationOrigin as AbbreviationOrigin
					}
				: {})
		};
	});
}

/** Narrows one Attribute as the core sends it: its answers carry ids and parent links. */
function decodeAttribute(value: unknown): WorkerAttributeDefinition {
	if (
		!isRecord(value) ||
		typeof value.id !== 'string' ||
		value.id.length === 0 ||
		typeof value.name !== 'string' ||
		value.name.length === 0 ||
		(value.kind !== 'category' && value.kind !== 'tag')
	) {
		throw new Error('Server returned an invalid attribute.');
	}

	return {
		id: value.id,
		name: value.name,
		kind: value.kind,
		answers: decodeAnswers(value.options)
	};
}

function decodeList<T>(value: unknown, decode: (item: unknown) => T, label: string): T[] {
	if (!Array.isArray(value)) throw new Error(`Server returned an invalid ${label}.`);

	return value.map((item) => decode(item));
}

export function decodeWorksiteDataset(value: unknown): WorksiteDataset {
	if (!isRecord(value) || !isAppSettings(value.settings)) {
		throw new Error('Server returned an invalid dataset.');
	}
	const reply = value as DatasetReply;

	return {
		workers: decodeList(reply.workers, (item) => item as Worker, 'Worker list'),
		attributes: decodeList(reply.attributes, decodeAttribute, 'attribute list'),
		agitations: decodeList(reply.agitations, (item) => item as Agitation, 'agitation list'),
		languages: decodeList(reply.languages, (item) => item as Language, 'language list'),
		worksite: reply.worksite ?? null,
		worksites: decodeList(reply.worksites, (item) => item as Worksite, 'Worksite list'),
		settings: value.settings
	};
}

/** Reads one full snapshot of the named Worksite, or of the remembered one when it is left out. */
export function getWorksiteDataset(
	id: string | null = readStoredActiveWorksiteId()
): Promise<WorksiteDataset> {
	return requestJson(
		'/api/dataset',
		{ cache: 'no-store', headers: id === null ? {} : { [activeWorksiteHeaderName]: id } },
		(status) => `Could not load the worksite (HTTP ${status}).`,
		decodeWorksiteDataset
	);
}
