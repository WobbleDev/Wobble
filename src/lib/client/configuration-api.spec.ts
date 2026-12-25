import { describe, expect, it } from 'vitest';
import { attributeWrites } from './configuration-api.ts';

describe('attributeWrites', () => {
	it('renames answers to options and keeps merge markers and order', () => {
		expect(
			attributeWrites([
				{
					id: 'dept',
					name: 'Department',
					kind: 'tag',
					answers: [{ id: 'a', value: 'A' }, { id: 'b', value: 'B', mergedInto: 'a' } as never]
				}
			])
		).toEqual([
			{
				id: 'dept',
				name: 'Department',
				kind: 'tag',
				options: [
					{ id: 'a', value: 'A' },
					{ id: 'b', value: 'B', mergedInto: 'a' }
				]
			}
		]);
		expect(attributeWrites([])).toEqual([]);
	});
});
