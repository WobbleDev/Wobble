import { describe, expect, it } from 'vitest';
import type { AttributeAnswer, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';
import { fromWorkerAttributeDefinitions, toWorkerAttributeDefinitions } from './attribute-draft.ts';
import { takeStoredAttributes, takeStoredValues } from './stored-changes.ts';

const role = (answers: AttributeAnswer[], id = 'role'): WorkerAttributeDefinition => ({
	id,
	name: id,
	kind: 'category',
	answers
});
const v = (id: string, parentId?: string, value = id): AttributeAnswer => ({
	id,
	value,
	...(parentId ? { parentId } : {})
});

/** The draft after `mine` edited `saved` here and `stored` replaced it elsewhere. */
function take(
	saved: WorkerAttributeDefinition[],
	mine: WorkerAttributeDefinition[],
	stored: WorkerAttributeDefinition[]
) {
	return toWorkerAttributeDefinitions(
		takeStoredAttributes(saved, fromWorkerAttributeDefinitions(mine), stored)
	);
}
/** The same for the values of one Attribute, as `id` or `id<parent`. */
function takeAnswers(saved: AttributeAnswer[], mine: AttributeAnswer[], stored: AttributeAnswer[]) {
	return take([role(saved)], [role(mine)], [role(stored)])[0].answers;
}
const shape = (answers: AttributeAnswer[]) =>
	answers.map(({ id, parentId }) => (parentId ? `${id}<${parentId}` : id));

describe('Attributes changed on two devices', () => {
	it('keeps each side’s change to a different part of one value', () => {
		const saved = [v('a'), v('b')];
		const mine = [v('a', undefined, 'Mine'), v('b')];
		const stored: AttributeAnswer[] = [
			v('b'),
			{ ...v('a', 'b'), abbreviation: 'AA', abbreviationOrigin: 'edited' }
		];
		expect(takeAnswers(saved, mine, stored)).toEqual([
			v('b'),
			{
				id: 'a',
				value: 'Mine',
				parentId: 'b',
				abbreviation: 'AA',
				abbreviationOrigin: 'edited'
			}
		]);
	});

	it('keeps an edited Short form whole when the other device clears it', () => {
		const form = (abbreviation: string): AttributeAnswer => ({
			...v('a'),
			abbreviation,
			abbreviationOrigin: 'edited'
		});
		const cleared: AttributeAnswer = {
			...v('a'),
			abbreviation: 'GEN',
			abbreviationOrigin: 'generated'
		};
		expect(takeAnswers([form('OLD')], [form('NEW')], [cleared])).toEqual([form('NEW')]);
	});

	it('does not keep the Short form of a name the person changed', () => {
		const generated = (value: string, abbreviation: string): AttributeAnswer => ({
			...v('a', undefined, value),
			abbreviation,
			abbreviationOrigin: 'generated'
		});
		const [attribute] = takeStoredAttributes(
			[role([v('a', undefined, 'Old')])],
			fromWorkerAttributeDefinitions([role([v('a', undefined, 'Mine')])]),
			[role([generated('Theirs', 'THR')])]
		);
		expect(attribute.answers).toEqual([v('a', undefined, 'Mine')]);
	});

	it('takes a new select mode and a regenerated Short form, which no one edited here', () => {
		const p = (value: string, abbreviation: string, more = {}): AttributeAnswer => ({
			...v('p', undefined, value),
			abbreviation,
			abbreviationOrigin: 'generated',
			...more
		});
		const saved = [role([p('Old', 'OLD'), v('c', 'p')])];
		const renamedChild = [role([p('Old', 'OLD'), v('c', 'p', 'Mine')])];
		const theirs = p('Theirs', 'THR', { mode: 'multi' });
		const [attribute] = takeStoredAttributes(
			toWorkerAttributeDefinitions(fromWorkerAttributeDefinitions(saved)),
			fromWorkerAttributeDefinitions(renamedChild),
			[role([theirs, v('c', 'p')])]
		);
		expect(attribute.answers).toEqual([theirs, v('c', 'p', 'Mine')]);
	});

	it('keeps a Type changed here, and takes one changed elsewhere', () => {
		const tag = { ...role([]), kind: 'tag' as const };
		expect(take([role([])], [tag], [{ ...role([]), name: 'Theirs' }])).toEqual([
			{ ...tag, name: 'Theirs' }
		]);
		expect(take([role([])], [{ ...role([]), name: 'Mine' }], [tag])).toEqual([
			{ ...tag, name: 'Mine' }
		]);
	});

	it('takes a removed branch away whole, and keeps a value renamed here with its parent', () => {
		const saved = [v('p'), v('c', 'p'), v('x')];
		const renamed = v('x', undefined, 'Mine');
		expect(shape(takeAnswers(saved, [v('p'), v('c', 'p'), renamed], [v('x')]))).toEqual(['x']);
		const child = v('c', 'p', 'Mine');
		expect(takeAnswers(saved, [v('p'), child, v('x')], [v('x')])).toEqual([v('p'), child, v('x')]);
	});

	it('keeps a value deleted here deleted, unless another device placed one under it', () => {
		const saved = [v('p'), v('x')];
		const renamed = v('p', undefined, 'Theirs');
		expect(shape(takeAnswers(saved, [v('x')], [renamed, v('x')]))).toEqual(['x']);
		expect(shape(takeAnswers(saved, [v('x')], [v('p'), v('new', 'p'), v('x')]))).toEqual([
			'p',
			'new<p',
			'x'
		]);
	});

	it('puts a value added under one that is merged here under the value it merged into', () => {
		const saved = [v('p'), v('q')];
		const mine = [{ ...v('p'), mergedInto: 'q' }, v('q')];
		expect(shape(takeAnswers(saved, mine, [v('p'), v('new', 'p'), v('q')]))).toEqual([
			'p',
			'new<q',
			'q'
		]);
		// Nothing is left to merge once the other device removes it.
		expect(shape(takeAnswers(saved, mine, [v('q')]))).toEqual(['q']);
	});

	it('leaves the stored place when each device put one value under the other', () => {
		const saved = [v('a'), v('b')];
		expect(shape(takeAnswers(saved, [v('a'), v('b', 'a')], [v('a', 'b'), v('b')]))).toEqual([
			'a<b',
			'b'
		]);
	});

	it('takes a new order, and keeps the person’s own order if they changed it', () => {
		const saved = [v('a'), v('b'), v('c')];
		const reversed = [v('c'), v('b'), v('new'), v('a')];
		expect(shape(takeAnswers(saved, [...saved, v('own')], reversed))).toEqual([
			'c',
			'own',
			'b',
			'new',
			'a'
		]);
		expect(shape(takeAnswers(saved, [v('b'), v('a'), v('c')], reversed))).toEqual([
			'b',
			'new',
			'a',
			'c'
		]);
	});

	it('makes one value of the same value added on both devices, with what is under it', () => {
		const mine = [v('a'), v('mine', undefined, 'Night'), v('under', 'mine')];
		expect(takeAnswers([v('a')], mine, [v('a'), v('theirs', undefined, 'night')])).toEqual([
			v('a'),
			v('theirs', undefined, 'Night'),
			v('under', 'theirs')
		]);
		// The same name under another value is another value.
		const under = takeAnswers(
			[v('a')],
			[v('a'), v('mine', 'a', 'Night')],
			[v('a'), v('theirs', undefined, 'Night')]
		);
		expect(shape(under)).toEqual(['a', 'mine<a', 'theirs']);
	});

	it('never leaves a value moved to another Attribute in two places, or in none', () => {
		const saved = [role([v('a'), v('b')], 'one'), role([v('c')], 'two')];
		const moved = [role([v('b')], 'one'), role([v('c'), v('a')], 'two')];
		const values = (list: WorkerAttributeDefinition[]) => list.map(({ answers }) => shape(answers));

		const other = [role([v('a'), v('b')], 'one'), role([v('c', undefined, 'Mine')], 'two')];
		expect(values(take(saved, other, moved))).toEqual([['b'], ['c', 'a']]);
		const renamed = [role([v('a', undefined, 'Mine'), v('b')], 'one'), saved[1]];
		expect(values(take(saved, renamed, moved))).toEqual([['a', 'b'], ['c']]);

		// Moved here; there, a value arrived under it.
		const under = [role([v('a'), v('new', 'a'), v('b')], 'one'), saved[1]];
		expect(values(take(saved, moved, under))).toEqual([
			['new', 'b'],
			['c', 'a']
		]);
	});
});

describe('Agitations and Languages changed on two devices', () => {
	const text = (id: string, label = id) => ({ id, text: label });
	const texts = (...args: Parameters<typeof takeStoredValues<'text'>>) => takeStoredValues(...args);

	it('follows the stored order, so a new value that sorts first is not an edit', () => {
		expect(texts([text('b')], [text('b'), text('a')], [text('a'), text('b')], 'text')).toEqual([
			text('a'),
			text('b')
		]);
	});

	it('keeps a rename made here over a rename and over a removal', () => {
		const saved = [text('a'), text('b')];
		const mine = [text('a', 'Mine'), text('b', 'Mine too')];
		expect(texts(saved, mine, [text('a', 'Theirs')], 'text')).toEqual(mine);
	});

	it('keeps a merge made here, and the value it merged into', () => {
		const saved = [text('a'), text('b')];
		const mine = [{ ...text('a'), mergedInto: 'b' }, text('b')];
		expect(texts(saved, mine, [text('a')], 'text')).toEqual(mine);
		// Nothing is left to merge once the other device removes it.
		const renamed = [{ ...mine[0], text: 'Mine' }, mine[1]];
		expect(texts(saved, renamed, [text('b')], 'text')).toEqual([text('b')]);
	});

	it('does not take a renamed or merged value for one that arrived with its name', () => {
		const arrived = [text('a'), text('theirs', 'Pay')];
		const renamed = [text('a', 'Pay')];
		expect(texts([text('a')], renamed, arrived, 'text')).toEqual([
			text('a', 'Pay'),
			text('theirs', 'Pay')
		]);
		const merged = [text('a'), { ...text('mine', 'Pay'), mergedInto: 'a' }];
		expect(texts([text('a')], merged, arrived, 'text')).toEqual([
			text('a'),
			{ ...text('mine', 'Pay'), mergedInto: 'a' },
			text('theirs', 'Pay')
		]);
	});

	it('merges into the stored value when both devices added it', () => {
		const mine = [{ ...text('a'), mergedInto: 'mine' }, text('mine', 'Pay')];
		expect(texts([text('a')], mine, [text('a'), text('theirs', 'pay')], 'text')).toEqual([
			{ ...text('a'), mergedInto: 'theirs' },
			text('theirs', 'Pay')
		]);
	});
});
