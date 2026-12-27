// @module-tag mapping
import { describe, expect, it } from 'vitest';
import type { WorkerGraphLink, WorkerGraphNode } from '../engine/graph.ts';
import {
	buildSolverGraph,
	encodeRegionKey,
	toLabAssessment,
	type SolverGroupingSpec
} from './network-graph.ts';

function worker(id: string, overrides: Partial<WorkerGraphNode> = {}): WorkerGraphNode {
	return {
		id,
		name: `Worker ${id}`,
		assessment: 'Unassessed',
		attributes: {},
		languages: ['en'],
		relationshipCount: 0,
		...overrides
	};
}

function link(source: string, target: string): WorkerGraphLink {
	return {
		id: JSON.stringify([source, target]),
		source,
		target,
		value: 1
	};
}

describe('encodeRegionKey', () => {
	it('encodes missing answers distinctly from literal keys and strips slashes', () => {
		expect(encodeRegionKey('')).toBe('missing');
		expect(encodeRegionKey('missing')).toBe('r_missing');
		expect(encodeRegionKey('parent')).toBe('r_parent');
		expect(encodeRegionKey('parent/child')).toBe('r_parent%2Fchild');
		expect(encodeRegionKey('parent/child')).not.toContain('/');
		expect(encodeRegionKey('parent')).not.toBe(encodeRegionKey('parent/child'));
		expect(encodeRegionKey('')).not.toBe(encodeRegionKey('missing'));
	});
});

describe('toLabAssessment', () => {
	it('maps every Wobble assessment to its lowercase solver equivalent', () => {
		expect(toLabAssessment('Leader')).toBe('leader');
		expect(toLabAssessment('Activist')).toBe('activist');
		expect(toLabAssessment('Supporter')).toBe('supporter');
		expect(toLabAssessment('Disengaged')).toBe('disengaged');
		expect(toLabAssessment('Hostile')).toBe('hostile');
		expect(toLabAssessment('Unassessed')).toBe('unassessed');
	});
});

describe('buildSolverGraph', () => {
	it('builds an empty graph cleanly', () => {
		const built = buildSolverGraph({ worksiteId: 'ws-empty', nodes: [], links: [] });
		expect(built.graph.id).toBe('ws-empty');
		expect(built.graph.nodes).toEqual([]);
		expect(built.graph.edges).toEqual([]);
		expect(built.graph.attribute_defs).toEqual([]);
		expect(built.groupingKeys).toEqual([]);
		expect(built.primaryLabels.size).toBe(0);
		expect(built.secondaryLabels.size).toBe(0);
		expect(built.graphRevision).toBeTruthy();
	});

	it('includes disconnected and isolated workers with zero ties', () => {
		const nodes = [
			worker('w1', { assessment: 'Leader', languages: ['en', 'es'] }),
			worker('w2', { assessment: 'Supporter', languages: [] }),
			worker('w3', { assessment: 'Unassessed', relationshipCount: 0 })
		];
		const built = buildSolverGraph({
			worksiteId: 'ws-1',
			nodes,
			links: [link('w1', 'w2')]
		});
		expect(built.graph.nodes.map((node) => node.id)).toEqual(['w1', 'w2', 'w3']);
		expect(built.graph.edges).toEqual([{ source: 'w1', target: 'w2', weight: 1, kind: 'tie' }]);
		expect(built.graph.nodes[0].assessment).toBe('leader');
		expect(built.graph.nodes[0].languages).toEqual(['en', 'es']);
		expect(built.graph.nodes[2].id).toBe('w3');
	});

	it('preserves all ties on a high-degree hub without truncation', () => {
		const hub = worker('hub', { assessment: 'Leader' });
		const spokes = Array.from({ length: 15 }, (_, index) =>
			worker(`s${String(index + 1).padStart(2, '0')}`)
		);
		const links = spokes.map((spoke) => link('hub', spoke.id));

		const built = buildSolverGraph({
			worksiteId: 'ws-hub',
			nodes: [hub, ...spokes],
			links
		});

		expect(built.graph.edges).toHaveLength(15);
		for (const spoke of spokes) {
			const expected =
				'hub' < spoke.id
					? { source: 'hub', target: spoke.id }
					: { source: spoke.id, target: 'hub' };
			expect(built.graph.edges).toContainEqual({ ...expected, weight: 1, kind: 'tie' });
		}
	});

	it('deduplicates undirected pairs, drops self-loops and excludes dangling endpoints', () => {
		const nodes = [worker('a'), worker('b'), worker('c')];
		const links = [
			link('b', 'a'),
			link('a', 'b'),
			link('a', 'a'),
			link('a', 'missing-worker'),
			link('ghost', 'b'),
			link('c', 'b')
		];

		const built = buildSolverGraph({ worksiteId: 'ws-dedupe', nodes, links });

		expect(built.graph.edges).toEqual([
			{ source: 'a', target: 'b', weight: 1, kind: 'tie' },
			{ source: 'b', target: 'c', weight: 1, kind: 'tie' }
		]);
	});

	it('encodes primary and secondary groupings distinctly even with duplicate display labels', () => {
		const nodes = [
			worker('w1', { name: 'Alex' }),
			worker('w2', { name: 'Alex' }),
			worker('w3', { name: 'Sam' }),
			worker('w4', { name: 'Pat' })
		];
		const grouping: SolverGroupingSpec = {
			primaryKey: 'dept',
			primaryLabel: 'Department',
			primaryRegions: [
				{ key: 'ops', label: 'Operations' },
				{ key: 'ops/sub', label: 'Operations' },
				{ key: '', label: 'No answer' }
			],
			secondaryKey: 'shift',
			secondaryLabel: 'Shift',
			secondaryRegions: [
				{ key: 'day', label: 'Day' },
				{ key: '', label: 'No answer' }
			],
			regionOf: new Map([
				['w1', { group: 'ops', subGroup: 'day' }],
				['w2', { group: 'ops/sub', subGroup: 'day' }],
				['w3', { group: '' }]
			])
		};

		const built = buildSolverGraph({
			worksiteId: 'ws-grouped',
			nodes,
			links: [link('w1', 'w2')],
			grouping
		});

		expect(built.groupingKeys).toEqual(['dept', 'shift']);
		expect(built.graph.default_grouping).toEqual(['dept', 'shift']);
		expect(built.graph.attribute_defs).toEqual([
			{
				key: 'dept',
				label: 'Department',
				values: ['r_ops', 'r_ops%2Fsub', 'missing']
			},
			{
				key: 'shift',
				label: 'Shift',
				values: ['r_day', 'missing']
			}
		]);
		expect(built.primaryLabels.get('r_ops')).toBe('Operations');
		expect(built.primaryLabels.get('r_ops%2Fsub')).toBe('Operations');
		expect(built.primaryLabels.get('missing')).toBe('No answer');
		expect(built.secondaryLabels.get('r_day')).toBe('Day');
		expect(built.secondaryLabels.get('missing')).toBe('No answer');

		const byId = new Map(built.graph.nodes.map((node) => [node.id, node]));
		expect(byId.get('w1')?.attributes).toEqual({ dept: 'r_ops', shift: 'r_day' });
		expect(byId.get('w2')?.attributes).toEqual({ dept: 'r_ops%2Fsub', shift: 'r_day' });
		expect(byId.get('w3')?.attributes).toEqual({ dept: 'missing', shift: 'missing' });
		expect(byId.get('w4')?.attributes).toEqual({ dept: 'missing', shift: 'missing' });
	});

	it('does not mutate input nodes or share mutable language arrays', () => {
		const languages = ['en'];
		const inputNode = worker('a', { languages });
		const snapshot = JSON.stringify(inputNode);

		const built = buildSolverGraph({
			worksiteId: 'ws-immut',
			nodes: [inputNode],
			links: []
		});

		built.graph.nodes[0].languages.push('fr');
		expect(JSON.stringify(inputNode)).toBe(snapshot);
		expect(languages).toEqual(['en']);
	});

	it('produces a deterministic graphRevision insensitive to order and invalidated by ties or attributes', () => {
		const a = worker('a', { assessment: 'Leader' });
		const b = worker('b', { assessment: 'Supporter' });
		const c = worker('c', { assessment: 'Unassessed' });
		const grouping: SolverGroupingSpec = {
			primaryKey: 'dept',
			primaryLabel: 'Department',
			primaryRegions: [
				{ key: 'north', label: 'North' },
				{ key: 'south', label: 'South' }
			],
			regionOf: new Map([
				['a', { group: 'north' }],
				['b', { group: 'south' }],
				['c', { group: 'north' }]
			])
		};

		const first = buildSolverGraph({
			worksiteId: 'ws-rev',
			nodes: [a, b, c],
			links: [link('a', 'b'), link('b', 'c')],
			grouping
		});
		const reordered = buildSolverGraph({
			worksiteId: 'ws-rev',
			nodes: [c, a, b],
			links: [link('c', 'b'), link('b', 'a')],
			grouping
		});
		const tieChanged = buildSolverGraph({
			worksiteId: 'ws-rev',
			nodes: [a, b, c],
			links: [link('a', 'b'), link('a', 'c')],
			grouping
		});
		const attrChanged = buildSolverGraph({
			worksiteId: 'ws-rev',
			nodes: [a, b, c],
			links: [link('a', 'b'), link('b', 'c')],
			grouping: {
				...grouping,
				regionOf: new Map([
					['a', { group: 'north' }],
					['b', { group: 'north' }],
					['c', { group: 'north' }]
				])
			}
		});
		const defChanged = buildSolverGraph({
			worksiteId: 'ws-rev',
			nodes: [a, b, c],
			links: [link('a', 'b'), link('b', 'c')],
			grouping: {
				...grouping,
				primaryLabel: 'Crew'
			}
		});

		expect(first.graphRevision).toBe(reordered.graphRevision);
		expect(first.graphRevision).not.toBe(tieChanged.graphRevision);
		expect(first.graphRevision).not.toBe(attrChanged.graphRevision);
		expect(first.graphRevision).not.toBe(defChanged.graphRevision);
	});
});
