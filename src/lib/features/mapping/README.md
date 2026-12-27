# features/mapping

The Mapping view: the Relationship map with its floating control strip (search, Group by, Filter),
the Assessment key that also filters, the dot-size key, the zoom cluster, and the worker card.

The drawn population is the shared projection's selection (`#lib/shared/workers/worker-population.ts`):
the Filter panel's Narrow to controls write ordinary Attribute conditions (`f`/`missing`) through
the same shared toggles the Workers view reads, so identical conditions select identical Worker
ids. The panel's other dropdowns only hide drawn answers, and the address's own `f`/`missing`
conditions open the same reading. A person is always one graph node, one Map table row and one
Relationship set, however many answers a Multi-Select holds.

## Grouping and stable filtering

Grouping eligibility reads each displayed Worker's own answers (`grouping/map-grouping.ts`): one
cell per displayed Worker, at the detail those answers can agree on. Either Attribute kind may
group; several held answers inside one displayed region stay one cell, and a Worker holding
answers in two regions is ambiguous rather than assigned a first value. An ordinary answer, an
exact direct-parent remainder and a Worker's no-answer reading carry distinct typed keys
(`#lib/shared/workers/region-identity.ts`), so a real answer that reads like the system reading keeps
its own identity. A choice is available only when every displayed Worker occupies exactly one
region; otherwise the Group by and Sub-group by lists do not offer it. An active choice that
stopped partitioning stays listed: the control names the conflicting Workers and regions, offers
narrowing filters simulated through the shared selector, and the map falls back to Free without
rewriting the address.

Once a Grouping is valid for the displayed workers, `grouping/grouping-placement.ts` builds the
solver's layout set and `SolverGroupingSpec` over every validly placeable Worker in the worksite.
Toggling filters that keep the Grouping valid therefore preserves node positions, region ordering
and world geometry: filtered-out workers are hidden in place rather than triggering a re-solve.
Filtered-out workers who are ambiguous or unresolved under the active Grouping or Sub-grouping are
omitted from the layout set rather than placed under an arbitrary answer. The solver never sees the
real Attribute definitions for that partition: a view-only synthetic definition carries the encoded
region keys (`encodeRegionKey` / `decodeRegionKey` in `solver/network-graph.ts`), so one graph node
per Worker, the Relationships and the Region identities stay unchanged.

Branch detail is the same shared hierarchy frontier Overview reads (`#lib/shared/workers/answer-hierarchy.ts`:
`normalizeExpansion`, the exact `#self:<attribute>:<answer>` remainder identity and the remainder
wording). The Group popover opens one displayed branch at a time: the branch is replaced by its
direct child regions and its occupied remainder, and an attempted expansion is refused before any
state or address write when it would put a displayed Worker in two regions. The chosen detail is
persisted by identity as repeated `x` (primary) and `xs` (secondary) entries; it is normalized
against the Attribute it names when restored, and an active detail that no longer partitions keeps
its ids, falls back to Free with the explanation, and can still be collapsed from the control.
Primary and secondary detail are independent, one graph node and one Map table row remain per
Worker, and a rename moves no identity, count, configured order or Relationship.

## Architecture: engine, solver, and renderer

Mapping's pure layout and drawing code lives in three folders that must not import the page
(Svelte, `$app/`, Tauri, translations, `client/` other than `generated/`, `shell/`, or `canvas/`).
ESLint (`eslint.config.js`) enforces direct imports; `engine/boundary.spec.ts` walks indirect
imports across `engine/`, `solver/` (excluding generated `wasm/`), and `renderer/`.

- **`engine/`** holds shared graph construction and layout vocabulary:
  - `graph.ts` builds the undirected Worker graph (`buildWorkerGraph`), extracts display values
    (`answerDisplay`), projects single region keys (`groupValue`, `bucketLabel`), and partitions
    Isolate neighbourhoods (`isolatedDegrees`).
  - `types.ts` defines `MapLayoutMode` (`'grouped' | 'free'`) and `NoAnswerWords`. Words reach the
    layout from the page via `noAnswerWords` in `map-view-model.ts`.
- **`solver/`** drives the Rust/WASM `wobble-map-engine` layout engine in Web Workers:
  - `wasm/` holds the generated `wasm-pack` output (rebuilt via `npm run build:map-wasm`; ignored by
    ESLint and knip).
  - `network-graph.ts` adapts Wobble's `WorkerGraphNode`/`WorkerGraphLink` graph and
    `SolverGroupingSpec` into the solver's `NetworkGraph` contract with stable IDs and collision-free
    encoded region keys.
  - `engine.worker.ts` and `plan.worker.ts` run candidate layout plans off the main thread;
    `composition.ts` compares and selects the winning plan (`Original`, `Neighborhoods`,
    `Floor plan`) using `route-audit.ts`, and `plan-cache.ts` caches solved plans.
  - `protocol.ts` and `types.ts` define worker messages and scene geometry (`LayoutScene`,
    `PositionedNode`, `HullContour`, `RoutedEdge`, `CameraState`).
  - `solver-client.ts` exposes `createMapSolver()` and `DEFAULT_LAYOUT_CONFIG` to the canvas.
- **`renderer/`** renders the solved `LayoutScene` onto an HTML Canvas 2D surface:
  - `archival-canvas.ts` (`ArchivalMapRenderer`) draws hulls, sub-hulls, routed ties, worker dots,
    labels, focus dimming, and theme-synced colours.
  - `geometry.ts`, `worker-batches.ts`, `label-routes.ts`, `focus-layer.ts`, `palette.ts`,
    `dot-size-key-lab.ts`, and `types.ts` hold the Canvas 2D helper layers and token lookups.

Positions are owned entirely by the deterministic solver; manual node and group dragging have been
removed. Pointer dragging pans the canvas, wheel/pinch zooms, and Reset re-frames the current view.

## Canvas, camera, and view state

`canvas/` connects the derived view state to the solver and Canvas 2D surface:

- `worker-relationship-map.svelte` builds the Worker graph, reads Grouping eligibility and
  full-worksite placement, runs the solver controller, derives filter/highlight/Isolate sets, and
  mounts the toolbar, canvas, worker card, and `MapTable`.
- `map-solver-controller.svelte.ts` (`createMapSolverController`) manages async solver lifecycle,
  worksite identity, graph revision, and stale-reply rejection.
- `map-canvas.svelte` owns the `<canvas>` element, drives `ArchivalMapRenderer`, manages drawable
  insets, theme-synced assessment colours, pointer/wheel/keyboard gestures, Isolate framing, hover
  tooltips, empty states, and published `data-*` scene/camera attributes (`data-scene-ready`,
  `data-scene-revision`, `data-camera-idle`, `data-camera-revision`, `data-solver-status`,
  `data-solver-winner`, node/tie/hull counts).
- `map-camera.svelte.ts` (`createLabCamera`) holds world-center camera math, animated glides,
  fit/reset framing, wheel/drag zoom, and the `PanZoom` contract consumed by the toolbar and zoom
  controls.
- `isolate-return.ts` saves and restores the camera when exiting Isolate: exact pan/zoom when the
  key and viewport size are unchanged, proportionally scaled via `cameraForSize` after a resize, and
  a fresh fit if the scene key changed.
- `map-grouping-model.svelte.ts`, `grouping-refusals.svelte.ts`, `map-toolbar.svelte`,
  `map-empty-state.svelte`, `map-undo-offer.svelte.ts`, `toolbar-search.svelte.ts`, and
  `toolbar-zoom.svelte.ts` handle Grouping/filter controls, refusal messaging, empty states, search,
  and zoom UI.

`map-view-model.ts` holds the pure view rules shared across Mapping: `resolveEffectiveLayout`,
`isolateNeighbourhood`, `isolateDrawnLinkIds`, `isIsolateInEffect`, `deriveVisibleGraph`,
`dossierNeighbours`, `cameraForSize`, `referenceFromCamera`, `viewportFactor`, and `noAnswerWords`.

## Isolate

Isolate is a focus over either Free or Grouped on a selected Worker. It never changes the layout
mode or re-solves positions:

- The selected Worker and its first-degree neighbours draw at full strength.
- Second-degree neighbours draw faded (ghosted).
- Relationships touching the selected Worker, between two first-degree Workers, and between a
  first- and second-degree Worker are drawn; ties between two second-degree Workers are omitted.
- Workers beyond the second degree are hidden — the one exception to every displayed Worker being
  drawn.
- Exiting Isolate restores the saved pre-Isolate camera through `isolate-return.ts`.

## Accessibility

The Canvas 2D surface itself is `aria-hidden="true"`. Two complementary accessible surfaces read
from the same scene and selection state:

- **`canvas/map-accessible-overlay.svelte`** mounts a transparent HTML button overlay over the
  canvas for keyboard navigation, focus management, and screen-reader Worker names without blocking
  pan/zoom gestures. Above 600 nodes it exposes hubs and the active/focused/labelled subset to keep
  DOM size bounded.
- **`map-table.svelte` / `map-table-model.ts`** provides a screen-reader-accessible tabular reading
  of Mapping with one row per drawn Worker, independent of the canvas drawing.

## Verification

- `npm run test:mapping:unit` runs all Mapping unit specs (`// @module-tag mapping`), including
  `engine/boundary.spec.ts`, `solver/solver.spec.ts`, `solver/network-graph.spec.ts`, and camera,
  grouping, table, and view-model specs.
- `npm run test:mapping` runs `test:mapping:unit`, builds the app and shim, and runs the fixed
  Mapping Playwright suite.
- To rebuild the WASM solver after editing `crates/wobble-map-engine`, run `npm run build:map-wasm`.

Check the local project glossary (`GLOSSARY.md`) before naming anything here — Mapping's vocabulary
is deliberately narrow.
