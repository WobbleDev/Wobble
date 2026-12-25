import type { AttributeAnswer, WorkerAttributeDefinition } from '#lib/domain-vocabulary.ts';

/** An Attribute answer in a Save payload; `mergedInto` folds it into the surviving answer's id. */
type AttributeAnswerWrite = AttributeAnswer & { mergedInto?: string };

/** An Attribute as the Save payload carries it: its answers, with ids and any merge marker. */
export type AttributeWrite = {
	id: string;
	name: string;
	kind: WorkerAttributeDefinition['kind'];
	options: AttributeAnswerWrite[];
};

/** The Save shapes an Attribute list travels as, so a save and a preview never disagree. */
export function attributeWrites(
	attributes: readonly WorkerAttributeDefinition[]
): AttributeWrite[] {
	return attributes.map((attribute) => ({
		id: attribute.id,
		name: attribute.name,
		kind: attribute.kind,
		options: attribute.answers
	}));
}
