import { describe, expect, it } from 'vitest';
import {
	multiPreviewState,
	nextMultiPreviewAction,
	previewBaselineKey,
	singleChoicePreview
} from './bulk-preview.ts';

describe('bulk-preview', () => {
	it('cycles mixed values through add, remove, and original', () => {
		expect(nextMultiPreviewAction('some', 'none')).toBe('add');
		expect(nextMultiPreviewAction('some', 'add')).toBe('remove');
		expect(nextMultiPreviewAction('some', 'remove')).toBe('none');
	});

	it('toggles all/none values between sole meaningful change and original', () => {
		expect(nextMultiPreviewAction('none', 'none')).toBe('add');
		expect(nextMultiPreviewAction('none', 'add')).toBe('none');
		expect(nextMultiPreviewAction('all', 'none')).toBe('remove');
		expect(nextMultiPreviewAction('all', 'remove')).toBe('none');
	});

	it('counts only workers that actually change for four workers with two holding', () => {
		expect(multiPreviewState(2, 4, 'none')).toEqual({ kind: 'mixed', count: 0 });
		expect(multiPreviewState(2, 4, 'add')).toEqual({ kind: 'add', count: 2 });
		expect(multiPreviewState(2, 4, 'remove')).toEqual({ kind: 'remove', count: 2 });
		expect(multiPreviewState(0, 4, 'none')).toEqual({ kind: 'unchanged', count: 0 });
		expect(multiPreviewState(4, 4, 'none')).toEqual({ kind: 'unchanged', count: 0 });
	});

	it('computes single-choice gains and losses', () => {
		const held = ['a', 'a', 'b', ''];
		expect(singleChoicePreview(held, 'b', 'b')).toEqual({
			losses: 0,
			gains: 3,
			hasChange: true
		});
		expect(singleChoicePreview(held, 'b', 'a')).toEqual({
			losses: 2,
			gains: 0,
			hasChange: true
		});
		expect(singleChoicePreview(['a', 'a'], 'a', 'a')).toEqual({
			losses: 0,
			gains: 0,
			hasChange: false
		});
	});

	it('changes baseline key when selection or values change', () => {
		expect(previewBaselineKey(['1', '2'], ['a', 'b'])).not.toBe(
			previewBaselineKey(['1', '2'], ['a', 'c'])
		);
		expect(previewBaselineKey(['1', '2'], ['a', 'b'])).not.toBe(previewBaselineKey(['1'], ['a']));
	});
});
