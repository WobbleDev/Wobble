// @module-tag mapping
import { describe, expect, it } from 'vitest';
import type {
	AttributeAnswer,
	Worker,
	WorkerAttributeDefinition,
	WorkerAttributeValues
} from '#lib/domain-vocabulary.ts';
import { m } from '#lib/paraglide/messages.js';
import { remainderIdentity } from '#lib/shared/workers/answer-hierarchy.ts';
import { NO_VALUE_REGION } from '#lib/shared/workers/region-identity.ts';
import { worker as baseWorker } from '#lib/testing/builders.ts';
import { answerIdOf, answerIdsFixture } from '#lib/testing/mapping/answer-fixtures.ts';
import type { WorkerGraphNode } from '../engine/graph.ts';
import { buildGroupingPlacement } from './grouping-placement.ts';
import type { AvailableGrouping, GroupingReading } from './grouping-types.ts';
import { readGrouping } from './map-grouping.ts';

type Option = { id?: string; value: string; parent?: string; parentId?: string };

function definition(
	id: string,
	name: string,
	kind: WorkerAttributeDefinition['kind'],
	options: Option[]
): WorkerAttributeDefinition {
	const answers: AttributeAnswer[] = options.map((option) => ({
		id: option.id ?? answerIdOf(id, option.value),
		value: option.value,
		...(option.parentId
			? { parentId: option.parentId }
			: option.parent
				? { parentId: answerIdOf(id, option.parent) }
				: {})
	}));
	return { id, name, kind, answers };
}

const makeWorker = (id: string, name: string, attributes: WorkerAttributeValues) =>
	baseWorker({ id, name, attributes });

function nodeOf(person: Worker): WorkerGraphNode {
	return {
		id: person.id,
		name: person.name,
		assessment: person.assessment,
		attributes: { ...person.attributes },
		relationshipCount: 0
	};
}

function requireAvailable(reading: GroupingReading): AvailableGrouping {
	if (reading.status !== 'available') {
		throw new Error(`Expected available grouping, got ${reading.status}: ${reading.reason.code}`);
	}
	return reading;
}

describe('buildGroupingPlacement', () => {
	it('produces identical nodes and spec under different filters that keep the grouping valid', () => {
		const dept = definition('dept', 'Department', 'category', [
			{ value: 'Logistics' },
			{ value: 'Sales' }
		]);
		const shift = definition('shift', 'Shift', 'tag', [{ value: 'Days' }, { value: 'Nights' }]);
		const attributes = [dept, shift];

		const people = [
			makeWorker('w1', 'Alice', answerIdsFixture({ dept: 'Logistics', shift: ['Days'] })),
			makeWorker('w2', 'Bob', answerIdsFixture({ dept: 'Sales', shift: ['Days'] })),
			makeWorker('w3', 'Cara', answerIdsFixture({ dept: 'Logistics', shift: ['Nights'] })),
			makeWorker('w4', 'Dan', answerIdsFixture({ shift: ['Nights'] }))
		];
		const allNodes = people.map(nodeOf);

		const unfiltered = requireAvailable(
			readGrouping({ nodes: allNodes, workers: people, attributes }, dept.id)
		);
		const daysOnly = requireAvailable(
			readGrouping({ nodes: allNodes.slice(0, 2), workers: people, attributes }, dept.id)
		);
		const nightsOnly = requireAvailable(
			readGrouping({ nodes: allNodes.slice(2), workers: people, attributes }, dept.id)
		);

		const fromUnfiltered = buildGroupingPlacement({
			allNodes,
			activeGrouping: unfiltered,
			primaryAttribute: dept
		});
		const fromDays = buildGroupingPlacement({
			allNodes,
			activeGrouping: daysOnly,
			primaryAttribute: dept
		});
		const fromNights = buildGroupingPlacement({
			allNodes,
			activeGrouping: nightsOnly,
			primaryAttribute: dept
		});

		expect(fromDays.nodes).toEqual(fromUnfiltered.nodes);
		expect(fromDays.spec).toEqual(fromUnfiltered.spec);
		expect(fromNights.nodes).toEqual(fromUnfiltered.nodes);
		expect(fromNights.spec).toEqual(fromUnfiltered.spec);
		expect(fromUnfiltered.nodes.map((n) => n.id)).toEqual(['w1', 'w2', 'w3', 'w4']);
		expect(fromUnfiltered.spec.primaryRegions.map((r) => r.key)).toEqual([
			NO_VALUE_REGION,
			answerIdOf('dept', 'Logistics'),
			answerIdOf('dept', 'Sales')
		]);
	});

	it('includes valid filtered-out workers and omits ambiguous or unresolved filtered-out workers', () => {
		const loc = definition('loc', 'Location', 'tag', [
			{ value: 'Central' },
			{ value: 'Store A', parent: 'Central' },
			{ value: 'Store B', parent: 'Central' },
			{ value: 'Store C' }
		]);
		const job = definition('job', 'Job', 'tag', [{ value: 'Cashier' }, { value: 'Stocker' }]);
		const attributes = [loc, job];

		const storeA = makeWorker(
			'a',
			'Anna',
			answerIdsFixture({ loc: ['Store A'], job: ['Cashier'] })
		);
		const storeB = makeWorker('b', 'Ben', answerIdsFixture({ loc: ['Store B'], job: ['Stocker'] }));
		const storeC = makeWorker(
			'c',
			'Cleo',
			answerIdsFixture({ loc: ['Store C'], job: ['Stocker'] })
		);
		const ambiguous = makeWorker(
			'amb',
			'Alex',
			answerIdsFixture({ loc: ['Store A', 'Store C'], job: ['Stocker'] })
		);
		const unresolved = makeWorker('unres', 'Uma', {
			loc: ['deleted-answer-id'],
			job: [answerIdOf('job', 'Stocker')]
		});
		const missing = makeWorker('miss', 'Mina', answerIdsFixture({ job: ['Stocker'] }));

		const allPeople = [storeA, storeB, storeC, ambiguous, unresolved, missing];
		const allNodes = allPeople.map(nodeOf);

		// Unfiltered reading is unavailable because of unresolved / ambiguous workers.
		const unfiltered = readGrouping({ nodes: allNodes, workers: allPeople, attributes }, loc.id);
		expect(unfiltered.status).toBe('unavailable');

		// Narrowing to Cashiers leaves only Anna, making the grouping valid.
		const narrowed = requireAvailable(
			readGrouping({ nodes: [nodeOf(storeA)], workers: allPeople, attributes }, loc.id)
		);

		const placement = buildGroupingPlacement({
			allNodes,
			activeGrouping: narrowed,
			primaryAttribute: loc
		});

		expect(placement.nodes.map((n) => n.id)).toEqual(['a', 'b', 'c', 'miss']);
		expect(placement.spec.regionOf.has('amb')).toBe(false);
		expect(placement.spec.regionOf.has('unres')).toBe(false);
		expect(placement.spec.regionOf.get('a')).toEqual({ group: answerIdOf('loc', 'Store A') });
		expect(placement.spec.regionOf.get('b')).toEqual({ group: answerIdOf('loc', 'Store B') });
		expect(placement.spec.regionOf.get('c')).toEqual({ group: answerIdOf('loc', 'Store C') });
		expect(placement.spec.regionOf.get('miss')).toEqual({ group: NO_VALUE_REGION });
		expect(placement.spec.primaryRegions.map((r) => r.key)).toEqual([
			NO_VALUE_REGION,
			answerIdOf('loc', 'Store A'),
			answerIdOf('loc', 'Store B'),
			answerIdOf('loc', 'Store C')
		]);
	});

	it('keeps missing answers distinct from direct parent remainders and a real answer named "No Department"', () => {
		const dept = definition('dept', 'Department', 'category', [
			{ value: 'No Department' },
			{ value: 'Ops' },
			{ value: 'Packing', parent: 'Ops' },
			{ value: 'Shipping', parent: 'Ops' }
		]);
		const attributes = [dept];

		const noValueWorker = makeWorker('missing', 'Mia', {});
		const realNoDeptWorker = makeWorker(
			'real',
			'Rory',
			answerIdsFixture({ dept: 'No Department' })
		);
		const parentRemainderWorker = makeWorker('rem', 'Remy', answerIdsFixture({ dept: 'Ops' }));
		const packingWorker = makeWorker('pack', 'Pat', answerIdsFixture({ dept: 'Packing' }));

		const people = [noValueWorker, realNoDeptWorker, parentRemainderWorker, packingWorker];
		const allNodes = people.map(nodeOf);
		const expandedIds = [answerIdOf('dept', 'Ops')];

		const active = requireAvailable(
			readGrouping({ nodes: allNodes, workers: people, attributes }, dept.id, { expandedIds })
		);

		const placement = buildGroupingPlacement({
			allNodes,
			activeGrouping: active,
			primaryAttribute: dept,
			expandedIds
		});

		const remainderKey = remainderIdentity('dept', answerIdOf('dept', 'Ops'));
		const realNoDeptKey = answerIdOf('dept', 'No Department');
		const packingKey = answerIdOf('dept', 'Packing');

		expect(placement.spec.primaryRegions).toEqual([
			{ key: NO_VALUE_REGION, label: 'No Department (No selection)' },
			{ key: realNoDeptKey, label: 'No Department' },
			{ key: packingKey, label: 'Packing' },
			{ key: remainderKey, label: `Ops (${m.overview_hierarchy_group_only()})` }
		]);
		expect(placement.spec.regionOf.get('missing')).toEqual({ group: NO_VALUE_REGION });
		expect(placement.spec.regionOf.get('real')).toEqual({ group: realNoDeptKey });
		expect(placement.spec.regionOf.get('rem')).toEqual({ group: remainderKey });
		expect(placement.spec.regionOf.get('pack')).toEqual({ group: packingKey });
	});

	it('keeps duplicate display names distinct with path-disambiguated labels', () => {
		const loc = definition('loc', 'Location', 'category', [
			{ id: 'east', value: 'East' },
			{ id: 'west', value: 'West' },
			{ id: 'east-north', value: 'North', parentId: 'east' },
			{ id: 'west-north', value: 'North', parentId: 'west' }
		]);
		const attributes = [loc];

		const people = [
			makeWorker('e1', 'Eve', { loc: 'east-north' }),
			makeWorker('w1', 'Will', { loc: 'west-north' })
		];
		const allNodes = people.map(nodeOf);

		const active = requireAvailable(
			readGrouping({ nodes: allNodes, workers: people, attributes }, loc.id)
		);

		const placement = buildGroupingPlacement({
			allNodes,
			activeGrouping: active,
			primaryAttribute: loc
		});

		expect(placement.spec.primaryRegions).toEqual([
			{ key: 'east-north', label: 'East / North' },
			{ key: 'west-north', label: 'West / North' }
		]);
		expect(placement.spec.regionOf.get('e1')).toEqual({ group: 'east-north' });
		expect(placement.spec.regionOf.get('w1')).toEqual({ group: 'west-north' });
	});

	it('includes valid filtered-out workers in sub-grouping and omits workers ambiguous on the sub-attribute', () => {
		const dept = definition('dept', 'Department', 'tag', [
			{ value: 'Logistics' },
			{ value: 'Sales' }
		]);
		const shift = definition('shift', 'Shift', 'tag', [
			{ value: 'Days' },
			{ value: 'Nights' },
			{ value: 'Swing' }
		]);
		const attributes = [dept, shift];

		const displayed = makeWorker(
			'w1',
			'Alice',
			answerIdsFixture({ dept: ['Logistics'], shift: ['Days'] })
		);
		const validFilteredOut = makeWorker(
			'w2',
			'Bob',
			answerIdsFixture({ dept: ['Sales'], shift: ['Nights'] })
		);
		const missingSubFilteredOut = makeWorker('w3', 'Cara', answerIdsFixture({ dept: ['Sales'] }));
		const ambiguousSubFilteredOut = makeWorker(
			'w4',
			'Dan',
			answerIdsFixture({ dept: ['Logistics'], shift: ['Days', 'Nights'] })
		);
		const unresolvedSubFilteredOut = makeWorker('w5', 'Eli', {
			dept: [answerIdOf('dept', 'Logistics')],
			shift: ['missing-shift-id']
		});
		const ambiguousPrimaryFilteredOut = makeWorker('w6', 'Fay', {
			dept: [answerIdOf('dept', 'Logistics'), answerIdOf('dept', 'Sales')],
			shift: [answerIdOf('shift', 'Days')]
		});

		const allPeople = [
			displayed,
			validFilteredOut,
			missingSubFilteredOut,
			ambiguousSubFilteredOut,
			unresolvedSubFilteredOut,
			ambiguousPrimaryFilteredOut
		];
		const allNodes = allPeople.map(nodeOf);

		// Unfiltered sub-grouping is unavailable because of Dan / Eli / Fay.
		const unfiltered = readGrouping({ nodes: allNodes, workers: allPeople, attributes }, dept.id, {
			subAttributeId: shift.id
		});
		expect(unfiltered.status).toBe('unavailable');

		// Narrowing to Alice makes both primary and secondary valid.
		const active = requireAvailable(
			readGrouping({ nodes: [nodeOf(displayed)], workers: allPeople, attributes }, dept.id, {
				subAttributeId: shift.id
			})
		);
		expect(active.subGrouping?.status).toBe('available');

		const placement = buildGroupingPlacement({
			allNodes,
			activeGrouping: active,
			primaryAttribute: dept,
			subAttribute: shift
		});

		expect(placement.nodes.map((n) => n.id)).toEqual(['w1', 'w2', 'w3']);
		expect(placement.spec.secondaryKey).toBe(shift.id);
		expect(placement.spec.secondaryLabel).toBe(shift.name);
		expect(placement.spec.secondaryRegions).toEqual([
			{ key: NO_VALUE_REGION, label: 'No Shift' },
			{ key: answerIdOf('shift', 'Days'), label: 'Days' },
			{ key: answerIdOf('shift', 'Nights'), label: 'Nights' }
		]);
		expect(placement.spec.regionOf.get('w1')).toEqual({
			group: answerIdOf('dept', 'Logistics'),
			subGroup: answerIdOf('shift', 'Days')
		});
		expect(placement.spec.regionOf.get('w2')).toEqual({
			group: answerIdOf('dept', 'Sales'),
			subGroup: answerIdOf('shift', 'Nights')
		});
		expect(placement.spec.regionOf.get('w3')).toEqual({
			group: answerIdOf('dept', 'Sales'),
			subGroup: NO_VALUE_REGION
		});
		expect(placement.spec.regionOf.has('w4')).toBe(false);
		expect(placement.spec.regionOf.has('w5')).toBe(false);
		expect(placement.spec.regionOf.has('w6')).toBe(false);
	});
});
